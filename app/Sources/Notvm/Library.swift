import Foundation
import Observation
import SwiftUI

/// The list of machines and the ones that are running.
@MainActor
@Observable
final class Library {
    private(set) var machines: [Machine] = []
    /// What each machine last printed.
    private(set) var consoles: [UUID: String] = [:]
    private(set) var running: Set<UUID> = []
    /// The snapshots of each machine's disk, and the machines whose disk is being copied.
    private(set) var snapshots: [UUID: [String]] = [:]
    private(set) var busy: Set<UUID> = []
    var problem: String?

    /// What the window shows, and the sheets and questions that menus open.
    var page: Page?
    var adding = false
    var creating = false
    var removing: Machine?
    var stopping: UUID?

    var selected: Machine? {
        guard case .machine(let id) = page else { return nil }
        return machines.first { $0.id == id }
    }

    private var processes: [UUID: Process] = [:]
    private var inputs: [UUID: Pipe] = [:]
    private var timer: Timer?

    /// The checkout of notvm that holds the binary and the firmware.
    let root: URL
    private let store: URL

    init() {
        let environment = ProcessInfo.processInfo.environment
        let configured = environment["NOTVM_ROOT"] ?? Bundle.main.object(forInfoDictionaryKey: "NotvmRoot") as? String
        root = URL(fileURLWithPath: configured ?? FileManager.default.currentDirectoryPath)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let directory = environment["NOTVM_LIBRARY"].map { URL(fileURLWithPath: $0) }
            ?? support.appendingPathComponent("notvm")
        try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        store = directory.appendingPathComponent("machines.json")
        load()
        refresh()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
    }

    private func load() {
        if let data = try? Data(contentsOf: store) {
            do {
                machines = try JSONDecoder().decode([Machine].self, from: data)
            } catch {
                // Keep the file: saving over it would lose the list.
                problem = "Could not read \(store.path): \(error.localizedDescription)"
            }
            return
        }
        let found: [(String, Machine.System, String)] = [
            ("Windows 11", .windows, "artifacts/win11.img"),
            ("Arch Linux", .linux, "artifacts/arch-uefi.img"),
        ]
        machines = found.compactMap { name, system, path in
            let disk = root.appendingPathComponent(path).path
            return FileManager.default.fileExists(atPath: disk) ? Machine(name: name, system: system, disk: disk) : nil
        }
        save()
    }

    private func save() {
        guard problem == nil else { return }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        do {
            try encoder.encode(machines).write(to: store, options: .atomic)
        } catch {
            problem = "Could not save the list of machines: \(error.localizedDescription)"
        }
    }

    func update(_ machine: Machine) {
        guard let index = machines.firstIndex(where: { $0.id == machine.id }), machines[index] != machine else { return }
        machines[index] = machine
        save()
    }

    @discardableResult
    func add(disk: URL) -> UUID {
        let name = disk.deletingPathExtension().lastPathComponent
        let system: Machine.System = name.lowercased().contains("win") ? .windows : .linux
        let machine = Machine(name: name, system: system, disk: disk.path)
        machines.append(machine)
        save()
        return machine.id
    }

    /// A machine with an empty disk of `gigabytes`, which takes up space only as it is written to.
    func create(name: String, system: Machine.System, gigabytes: Int, installer: URL?) -> UUID? {
        var machine = Machine(name: name, system: system, disk: "")
        let disk = disks.appendingPathComponent("\(machine.id.uuidString).img")
        do {
            try FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
            try Data().write(to: disk, options: .withoutOverwriting)
            let file = try FileHandle(forWritingTo: disk)
            defer { try? file.close() }
            try file.truncate(atOffset: UInt64(gigabytes) << 30)
        } catch {
            problem = "Could not make the disk: \(error.localizedDescription)"
            return nil
        }
        machine.disk = disk.path
        machine.installer = installer?.path
        machines.append(machine)
        save()
        return machine.id
    }

    private var disks: URL { store.deletingLastPathComponent().appendingPathComponent("Disks") }

    /// Run `notvm snapshot`, which knows what belongs to a machine: its disk, UEFI variables and TPM.
    private func snapshot(_ arguments: [String]) async -> String? {
        let binary = binary
        let result: (Int32, String, String)? = await Task.detached {
            let process = Process()
            let output = Pipe(), errors = Pipe()
            process.executableURL = binary
            process.arguments = ["snapshot"] + arguments
            process.standardOutput = output
            process.standardError = errors
            guard (try? process.run()) != nil else { return nil }
            let out = output.fileHandleForReading.readDataToEndOfFile()
            let err = errors.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            return (process.terminationStatus, String(decoding: out, as: UTF8.self), String(decoding: err, as: UTF8.self))
        }.value
        guard let (status, out, err) = result else {
            problem = "Could not run \(binary.path). Build notvm first (see the README)."
            return nil
        }
        if status != 0 {
            problem = err.trimmingCharacters(in: .whitespacesAndNewlines)
            return nil
        }
        return out
    }

    func loadSnapshots(_ machine: Machine) async {
        // The disk of a running machine is locked, and the list does not need it.
        let list = await snapshot([machine.disk, "list"]) ?? ""
        snapshots[machine.id] = list.split(separator: "\n").map(String.init)
    }

    /// `verb` is `save`, `restore` or `delete`.
    func snapshot(_ verb: String, _ name: String, of machine: Machine) async {
        guard !running.contains(machine.id), busy.insert(machine.id).inserted else { return }
        _ = await snapshot([machine.disk, verb, name])
        await loadSnapshots(machine)
        busy.remove(machine.id)
    }

    /// A second machine with a copy of this one's disk. On APFS the copy takes no time and no space at first.
    func duplicate(_ machine: Machine) async -> UUID? {
        guard !running.contains(machine.id), busy.insert(machine.id).inserted else { return nil }
        defer { busy.remove(machine.id) }
        var twin = machine
        twin.id = UUID()
        twin.name = "\(machine.name) copy"
        // The kind of a disk is told by its name, so the copy keeps the ending.
        let kind = URL(fileURLWithPath: machine.disk).pathExtension == "ndisk" ? "ndisk" : "img"
        twin.disk = disks.appendingPathComponent("\(twin.id.uuidString).\(kind)").path
        try? FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
        guard await snapshot([machine.disk, "duplicate", twin.disk]) != nil else { return nil }
        machines.append(twin)
        save()
        return twin.id
    }

    /// Take a machine off the list. Its disk stays where it is, unless the app made it and `trash` is asked for.
    func remove(_ id: UUID, trash: Bool = false) {
        guard !running.contains(id), let machine = machines.first(where: { $0.id == id }) else { return }
        if trash && owns(machine) {
            do {
                // The disk, and what is kept beside it.
                for suffix in ["", ".nvram", ".tpm", ".snapshots"] {
                    let file = URL(fileURLWithPath: machine.disk + suffix)
                    if FileManager.default.fileExists(atPath: file.path) {
                        try FileManager.default.trashItem(at: file, resultingItemURL: nil)
                    }
                }
            } catch {
                problem = "Could not move the disk to the Trash: \(error.localizedDescription)"
                return
            }
        }
        machines.removeAll { $0.id == id }
        if page == .machine(id) { page = machines.first.map { .machine($0.id) } }
        save()
    }

    /// Whether the app made the disk, rather than being pointed at it.
    func owns(_ machine: Machine) -> Bool {
        URL(fileURLWithPath: machine.disk).deletingLastPathComponent().standardizedFileURL == disks.standardizedFileURL
            && machines.filter { $0.disk == machine.disk }.count == 1
    }

    func move(_ from: IndexSet, to: Int) {
        machines.move(fromOffsets: from, toOffset: to)
        save()
    }

    /// Files dropped on the window: an installer gets a new machine made for it, anything else is a disk.
    @discardableResult
    func accept(_ urls: [URL]) -> Bool {
        var taken = false
        for url in urls where !url.hasDirectoryPath {
            if url.pathExtension.lowercased() == "iso" {
                let name = url.deletingPathExtension().lastPathComponent
                let system: Machine.System = name.lowercased().contains("win") ? .windows : .linux
                if let id = create(name: name, system: system, gigabytes: 64, installer: url) {
                    page = .machine(id)
                    taken = true
                }
            } else if ["img", "raw", "ndisk"].contains(url.pathExtension.lowercased()) {
                page = .machine(add(disk: url))
                taken = true
            }
        }
        return taken
    }

    /// A snapshot named for the time.
    func takeSnapshot(of machine: Machine) async {
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyy-MM-dd_HH.mm.ss"
        await snapshot("save", formatter.string(from: .now), of: machine)
    }

    func log(of id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).log")
    }

    func capture(of id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).pcap")
    }

    /// The program and firmware inside the app, or those of a checkout when there are none (`swift run`), or when
    /// `NOTVM_ROOT` asks for them.
    private var binary: URL { bundled("Contents/Helpers/notvm") ?? root.appendingPathComponent("target/release/notvm") }
    private var firmware: URL {
        bundled("Contents/Resources/notvm-efi.fd") ?? root.appendingPathComponent("artifacts/notvm-efi.fd")
    }

    private func bundled(_ path: String) -> URL? {
        guard ProcessInfo.processInfo.environment["NOTVM_ROOT"] == nil else { return nil }
        let file = Bundle.main.bundleURL.appendingPathComponent(path)
        return FileManager.default.fileExists(atPath: file.path) ? file : nil
    }

    /// What Start runs, for pasting into a terminal.
    func commandLine(_ machine: Machine) -> String {
        let words = [binary.path] + machine.arguments(firmware: firmware.path, capture: capture(of: machine.id).path)
        return words.map { word in
            word.allSatisfy { $0.isLetter || $0.isNumber || "-_./:".contains($0) }
                ? word : "'" + word.replacingOccurrences(of: "'", with: "'\\''") + "'"
        }.joined(separator: " ")
    }

    /// Type a line on the machine's serial console.
    func type(_ line: String, into id: UUID) {
        // Ctrl-A starts the console's own commands, which the buttons are for.
        send(line.replacingOccurrences(of: "\u{1}", with: "") + "\r", to: id)
    }

    /// Whether any notvm, started from here or not, holds the disk.
    static func inUse(_ disk: String) -> Bool {
        let descriptor = open(disk, O_RDONLY)
        guard descriptor >= 0 else { return false }
        defer { close(descriptor) }
        if flock(descriptor, LOCK_SH | LOCK_NB) != 0 { return true }
        flock(descriptor, LOCK_UN)
        return false
    }

    func start(_ machine: Machine) {
        guard processes[machine.id] == nil, !busy.contains(machine.id) else { return }
        guard FileManager.default.fileExists(atPath: machine.disk) else {
            problem = "The disk \(machine.disk) is not there."
            return
        }
        guard !Self.inUse(machine.disk) else {
            problem = "\(machine.name) is already running."
            return
        }
        for needed in [binary, firmware] where !FileManager.default.fileExists(atPath: needed.path) {
            problem = "\(needed.path) is missing. Build notvm first (see the README)."
            return
        }
        // A file, not a pipe: the machine keeps running, and printing, if the app is closed.
        let log = log(of: machine.id)
        FileManager.default.createFile(atPath: log.path, contents: nil)
        guard let output = try? FileHandle(forWritingTo: log) else {
            problem = "Cannot write \(log.path)."
            return
        }
        let process = Process()
        let input = Pipe()
        process.executableURL = binary
        // Where relative paths among a machine's options are looked for.
        process.currentDirectoryURL = store.deletingLastPathComponent()
        process.arguments = machine.arguments(firmware: firmware.path, capture: capture(of: machine.id).path)
        var environment = ProcessInfo.processInfo.environment
        if machine.system != .windows && machine.graphics && machine.acceleration { environment["NOTVM_3D"] = "1" }
        process.environment = environment
        process.standardInput = input
        process.standardOutput = output
        process.standardError = output
        let id = machine.id
        process.terminationHandler = { [weak self] ended in
            let status = ended.terminationStatus
            Task { @MainActor in self?.ended(id, status: status) }
        }
        do {
            try process.run()
        } catch {
            problem = "Could not start \(machine.name): \(error.localizedDescription)"
            return
        }
        processes[id] = process
        inputs[id] = input
        running.insert(id)
    }

    private func ended(_ id: UUID, status: Int32) {
        // The last of what it printed, while it still counts as running.
        refresh()
        processes[id] = nil
        inputs[id] = nil
        refresh()
        if status != 0 {
            let name = machines.first { $0.id == id }?.name ?? "The machine"
            problem = "\(name) stopped with an error. Its console says why."
        }
    }

    /// Press the power button: the system in the machine shuts itself down.
    func shutDown(_ id: UUID) { request("shutdown", else: "\u{1}p", of: id) }

    /// Cut the power, as holding the button of a real computer would.
    func forceStop(_ id: UUID) { request("stop", else: "\u{1}x", of: id) }

    /// Whether the serial console can be typed into: only that of a machine this run of the app started.
    func hasConsole(_ id: UUID) -> Bool { inputs[id] != nil }

    /// Ask over the control socket; a disposable machine beside another on the same disk has none, and is asked
    /// through its console.
    private func request(_ request: String, else keys: String, of id: UUID) {
        if processes[id] != nil && machines.first(where: { $0.id == id })?.disposable == true {
            send(keys, to: id)
        } else if let machine = machines.first(where: { $0.id == id }), Control.ask(machine.disk, request) != nil {
            return
        } else {
            send(keys, to: id)
        }
    }

    private func send(_ keys: String, to id: UUID) {
        try? inputs[id]?.fileHandleForWriting.write(contentsOf: Data(keys.utf8))
    }

    private func refresh() {
        // Machines started here are known from their processes; the others answer on their sockets.
        let found = Set(machines.filter { processes[$0.id] != nil || Control.ask($0.disk, "status") != nil }.map(\.id))
        if running != found { running = found }
        for id in running {
            guard let file = try? FileHandle(forReadingFrom: log(of: id)) else { continue }
            defer { try? file.close() }
            let size = (try? file.seekToEnd()) ?? 0
            try? file.seek(toOffset: size > 20_000 ? size - 20_000 : 0)
            let text = String(decoding: (try? file.readToEnd()) ?? Data(), as: UTF8.self)
            let plain = text.replacingOccurrences(
                of: "\u{1B}\\[[0-9;?=]*[A-Za-z]", with: "", options: .regularExpression
            ).replacingOccurrences(of: "\r", with: "")
            if consoles[id] != plain { consoles[id] = plain }
        }
    }
}
