import Foundation
@preconcurrency import UserNotifications
import Observation
import os
import SwiftUI

/// The list of machines and the ones that are running.
@MainActor
@Observable
final class Library {
    private(set) var machines: [Machine] = []
    /// What each machine last printed.
    private(set) var consoles: [UUID: String] = [:]
    private(set) var running: Set<UUID> = []
    /// What each running machine says of itself, and what it is using.
    private(set) var statuses: [UUID: Control.Status] = [:]
    /// Whether each running machine was last told that the Mac is under pressure (hot, or in Low Power Mode).
    @ObservationIgnored var told: [UUID: Bool] = [:]
    /// The ports each running machine has been asked to forward.
    private var forwarded: [UUID: Set<String>] = [:]
    private(set) var usage: [UUID: Usage] = [:]
    /// The latest of those, a second apart, for the graphs.
    private(set) var history: [UUID: [Usage]] = [:]
    nonisolated static let historyLength = 60
    /// When the app first saw each running machine.
    private(set) var since: [UUID: Date] = [:]
    /// The last picture of each machine's screen.
    private(set) var pictures: [UUID: NSImage] = [:]
    /// The snapshots of each machine's disk, and the machines whose disk is being copied.
    private(set) var snapshots: [UUID: [String]] = [:]
    /// What each of them takes of the disk's room, where that can be told.
    private(set) var snapshotSizes: [UUID: [String: Int64]] = [:]
    /// The small picture kept with each snapshot, where there is one.
    private(set) var snapshotPictures: [UUID: [String: NSImage]] = [:]
    /// What is being done to a machine's disk, by machine, as its page says it.
    private(set) var activity: [UUID: String] = [:]
    /// The machines whose disks are being worked on, which are not to be touched meanwhile.
    var busy: Set<UUID> { Set(activity.keys) }
    /// What takes a while and has no machine's page to say it on yet, such as opening an exported machine.
    private(set) var working: [String] = []
    var problem: String? {
        didSet {
            // A heading and a report go with the message they were set after, never with one that replaces it.
            (problemTitle, crashReport) = (nil, nil)
            // What was kept of a thrown-away machine goes with a message that is replaced. One dismissed may be on its
            // way to the report, which clears up after itself.
            if problem != nil { discardKept(problemKept) }
            (problemMachine, problemKept, problemResume, problemEject) = (nil, nil, nil, nil)
            guard let problem else { return }
            problemsRaised += 1
            // Read with: log show --predicate 'subsystem == "dev.ethanda.notvm"' --info --last 1d
            // The words can hold file names, which the system keeps out of the log unless it is asked for them.
            Self.log.error("\(problem, privacy: .private)")
            showMainWindow?()
        }
    }
    /// How many problems there have been, so that one raised by a call can be told from one that was there before it.
    @ObservationIgnored private(set) var problemsRaised = 0
    /// What `problem` is about, as its alert's heading says it. Set it after `problem`, which clears it.
    var problemTitle: String?
    /// The report notvm wrote when the machine of `problem` crashed, to show in the Finder. Set it after `problem`,
    /// which clears it.
    var crashReport: URL?
    /// The machine of `problem`, when it stopped with an error, so that it can be reported; and for one that was thrown
    /// away, what was kept of it for that. Set them after `problem`, which clears them.
    var problemMachine: UUID?
    var problemKept: URL?
    /// The machine of `problem` when it could not carry on from its saved state with the settings it has now, so that
    /// the ones it was suspended with can be offered. Set it after `problem`, which clears it.
    var problemResume: UUID?
    /// The machine of `problem` when it has no room for another USB stick, so that ejecting them can be offered. Set it
    /// after `problem`, which clears it.
    var problemEject: UUID?
    /// The machines being shut down to be started again.
    var restarts: [UUID: Restart] = [:]
    /// The restart being asked about.
    var restartAsked: Restart.Request?
    /// The machine whose ssh is to be set up, as a menu asks its page to.
    var sshAsked: UUID?
    /// The machine whose screen floats in the small window, and what opens and closes that window; tests do neither.
    var floating: UUID?
    @ObservationIgnored var showFloating: (Library) -> Void = { FloatingPanel.show($0) }
    @ObservationIgnored var hideFloating: () -> Void = { FloatingPanel.hide() }
    /// The large preview, while it is up.
    var previewing: Preview?
    @ObservationIgnored weak var keyboardWasAt: NSResponder?
    /// The machines that may hold a USB stick of files, as far as this run of the app knows.
    var sticksMayBeIn: Set<UUID> = []
    /// The notices that offer to eject a machine's sticks, which go when the sticks do.
    @ObservationIgnored var stickNotices: [UUID: [UUID]] = [:]
    private static let log = Logger(subsystem: "dev.ethanda.notvm", category: "library")
    /// Whether the main window is on the screen, for what is said only there; tests say.
    @ObservationIgnored var mainWindowShown: @MainActor () -> Bool = {
        NSApp?.windows.contains { window in
            window.identifier?.rawValue.hasPrefix("main") == true && window.isVisible
                && window.occlusionState.contains(.visible)
        } ?? false
    }
    /// Brings the main window back, which is where problems and questions are shown.
    @ObservationIgnored var showMainWindow: (() -> Void)?
    /// The system the welcome was told, for the form that makes a machine.
    var preferredSystem: Machine.System = .linux
    /// The installer the welcome was told, by its id, for the form that makes a machine. Kept only until that form has
    /// read it, so that a later New Machine starts plain.
    var preferredInstaller: String?
    /// Whether the welcome is shown on the main window. Kept here, rather than sent as a one-off message, so that a
    /// request made while the window is still being opened is there for it when it appears.
    var welcoming = false

    /// What the window shows, and the sheets and questions that menus open.
    var page: Page? {
        didSet {
            UserDefaults.standard.set(page?.stored, forKey: Settings.page)
            // What was gone to is not left behind a preview.
            if page != oldValue { closePreview() }
        }
    }
    var adding = false
    var creating = false
    /// An installer image opened from outside, for the form that makes a machine, or the welcome, to take.
    var openedImage: URL?
    /// The report sheet, while it is open.
    var reporting: ReportRequest?
    var removing: Machine?
    /// The machine last taken off the list with its disk kept, for Edit > Put Back Removed Machine, which is there
    /// after the notice that offers it has gone.
    var lastRemoved: RemovedMachine?
    var stopping: UUID?
    var showingPalette = false
    /// What is typed in the sidebar's search field. The overview filters its machines by it too.
    var machineQuery = ""
    /// An installer image dropped on the window, waiting to be told what to do with it.
    var trying: URL?
    /// How many times running each throwaway machine has not been found.
    @ObservationIgnored private var gone: [UUID: Int] = [:]

    var selected: Machine? {
        guard case .machine(let id) = page else { return nil }
        return machines.first { $0.id == id }
    }

    private var processes: [UUID: Process] = [:]
    /// Which machines are already running is only known after this.
    @ObservationIgnored private var firstLook: Task<Void, Never>?
    /// Wait until the machines that were running when the app opened are known.
    func looked() async { await firstLook?.value }

    /// Whether this run of the app has a program of the machine's that it has not seen end.
    func isStartedHere(_ id: UUID) -> Bool { processes[id] != nil }

    /// Machines whose power was cut on purpose, which is not an error.
    @ObservationIgnored private var forced: Set<UUID> = []
    /// Whether each machine this run of the app started was given the helper's server.
    @ObservationIgnored private var startedWithHelper: [UUID: Bool] = [:]
    /// Raised when something on disk that the views show has changed.
    private(set) var stateRevision = 0
    private var inputs: [UUID: Pipe] = [:]
    private var timer: Timer?
    private var meter = Meter()
    /// Kept here, not in the view, so that a download goes on being shown when the page is left and come back to.
    @ObservationIgnored let downloads = Downloads()
    /// Views showing a picture: while there are any, pictures of the running machines are taken.
    private var watchers = 0
    private var picturing = false
    /// Each machine's log as it was when its console was last read, and how many reads there have been, for tests.
    @ObservationIgnored private var consoleLooks: [UUID: ConsoleLook] = [:]
    @ObservationIgnored private(set) var consoleReads = 0
    /// The picture last read from each machine's file, and what the file held.
    @ObservationIgnored private var readPictures: [UUID: (file: Data, picture: NSImage)] = [:]
    private var ticks = 0
    /// Holds the Mac awake while machines run, if asked for.
    private var awake: NSObjectProtocol?

    /// The checkout of notvm that holds the binary and the firmware.
    let root: URL
    private let store: URL
    /// The library: the folder of the list of machines, and of what the app keeps about each.
    var folder: URL { store.deletingLastPathComponent() }
    /// Where the machines' logs go: the library when NOTVM_LIBRARY is set, ~/Library/Logs/notvm/machines otherwise.
    /// Tests give it a folder of their own.
    @ObservationIgnored var machineLogs: URL
    /// Where notvm writes its crash reports; tests give it another.
    @ObservationIgnored var crashFolder = Library.crashReports
    /// How a file is put in the Trash; tests keep theirs out of the user's.
    @ObservationIgnored var moveToTrash: (URL) throws -> Void = {
        try FileManager.default.trashItem(at: $0, resultingItemURL: nil)
    }
    /// Starts a machine the app has just made, and says whether it is running; tests start nothing.
    @ObservationIgnored var launch: @MainActor (Library, Machine) -> Bool = {
        $0.start($1)
        return $0.running.contains($1.id)
    }
    /// The list on disk could be neither read nor set aside, so saving would write over it.
    private var listIsKept = false
    /// Set for pictures of the app, whose machines are made up: none is asked how it is, and no tool is run.
    @ObservationIgnored var stillLife = false
    /// Set for pictures of the app: what the page or palette that owns it opens with.
    @ObservationIgnored var asked: Asked?

    /// What a page is asked or told inside itself, where nothing outside it can set it.
    enum Asked: Equatable {
        case discardSavedState
        case restore(String)
        case delete(String)
        case grow(gigabytes: Int)
        /// Every name of a machine's hardware, shown.
        case names
        /// Words already typed into the command palette.
        case palette(String)
    }

    init() {
        let environment = ProcessInfo.processInfo.environment
        let configured = environment["NOTVM_ROOT"] ?? Bundle.main.object(forInfoDictionaryKey: "NotvmRoot") as? String
        root = URL(fileURLWithPath: configured ?? FileManager.default.currentDirectoryPath)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let directory = environment["NOTVM_LIBRARY"].map { URL(fileURLWithPath: $0) }
            ?? support.appendingPathComponent("notvm")
        Self.prepare(directory, tighten: environment["NOTVM_LIBRARY"] == nil)
        store = directory.appendingPathComponent("machines.json")
        machineLogs = environment["NOTVM_LIBRARY"] == nil ? Support.logsFolder.appendingPathComponent("machines") : directory
        load()
        for machine in machines { _ = forgettingOutgrownSize(machine) }
        // Pictures a notice was showing when the app was quit, or that were being shared.
        try? FileManager.default.removeItem(at: shots)
        for machine in machines {
            pictures[machine.id] = NSImage(contentsOf: picture(of: machine.id))
        }
        firstLook = Task {
            await poll()
            noteRunningAtLaunch()
            for machine in machines where machine.startWithApp == true && !running.contains(machine.id) {
                start(machine)
            }
        }
        let timer = Timer(timeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
        // In every mode: while the app waits for machines to stop before quitting, the run loop is not in the usual one.
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    /// Make the library folder for the person alone: it holds disks, pictures of screens and captures of traffic. One
    /// that is already there is left as it is, unless it is the app's own (`tighten`), which an earlier version made
    /// readable by others.
    nonisolated static func prepare(_ folder: URL, tighten: Bool) {
        var found = stat()
        if lstat(folder.path, &found) == 0 {
            if tighten, found.st_mode & S_IFMT == S_IFDIR, found.st_uid == getuid(), found.st_mode & 0o077 != 0 {
                chmod(folder.path, 0o700)
            }
            return
        }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
    }

    private func load() {
        do {
            let data = try Data(contentsOf: store)
            do {
                let entries = try JSONDecoder().decode([ListEntry].self, from: data)
                // An earlier version left the mark on machines that were kept.
                machines = entries.compactMap(\.machine).map { Self.keptIfKept($0) }
                if machines.count < entries.count { keepUnreadable(data, lost: entries.count - machines.count) }
            } catch {
                setListAside()
            }
        } catch CocoaError.fileReadNoSuchFile where FileManager.default.fileExists(atPath: folder.path) {
            findMachines()
        } catch CocoaError.fileReadNoSuchFile {
            // The folder is a link to a drive that is not there, or could not be made. The list on that drive may come
            // back while the app is open, and an empty one is not to be written over it.
            listIsKept = true
            problem = String(localized: """
                The library folder \(folder.path) cannot be found. If it is on another drive, connect the drive and open \
                notvm again. Changes will not be saved until then.
                """)
        } catch {
            listIsKept = true
            problem = String(localized: """
                Could not read the list of machines at \(store.path): \(error.localizedDescription) \
                Changes will not be saved until notvm can read it. Check the file’s permissions, then \
                open notvm again.
                """)
        }
    }

    /// One entry of the list, which may be one this version cannot read, such as a kind of system it does not know.
    private struct ListEntry: Decodable {
        let machine: Machine?
        init(from decoder: Decoder) { machine = try? Machine(from: decoder) }
    }

    /// Where a copy of a list that could not all be read goes.
    private var unreadableCopy: URL {
        folder.appendingPathComponent("machines-unreadable-\(Int(Date().timeIntervalSince1970)).json")
    }

    /// Some entries could not be read. The file as it is gets a copy of its own before anything is saved over it.
    private func keepUnreadable(_ data: Data, lost: Int) {
        let copy = unreadableCopy
        do {
            try data.write(to: copy, options: .withoutOverwriting)
        } catch {
            listIsKept = true
            problem = String(localized: """
                Part of the list of machines at \(store.path) could not be read, and a copy of it could not be made: \
                \(error.localizedDescription) Changes will not be saved.
                """)
            return
        }
        save()
        problem = lost == 1
            ? String(localized: "One machine could not be read. The rest are here, and the old list is at \(copy.path).")
            : String(localized: "\(lost) machines could not be read. The rest are here, and the old list is at \(copy.path).")
    }

    /// Move a list that makes no sense out of the way, so that it can be repaired, and start an empty one.
    private func setListAside() {
        let copy = unreadableCopy
        do {
            try FileManager.default.moveItem(at: store, to: copy)
        } catch {
            listIsKept = true
            problem = String(localized: """
                The list of machines at \(store.path) is damaged and could not be moved aside: \
                \(error.localizedDescription) Changes will not be saved.
                """)
            return
        }
        save()
        problem = String(localized: """
            The list of machines was damaged, so notvm started a new one. The old list is at \
            \(copy.path). Your disks are untouched: add them again with File ▸ Use an Existing Disk.
            """)
    }

    /// On the first run: the disks the scripts in the checkout make.
    private func findMachines() {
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
        guard !listIsKept else { return }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        do {
            let data = try encoder.encode(machines)
            // The list as it was is kept beside the new one, in case this one is not what was meant.
            if let old = try? Data(contentsOf: store), old != data {
                try? old.write(to: folder.appendingPathComponent("machines.json.bak"), options: .atomic)
            }
            try data.write(to: store, options: .atomic)
        } catch {
            problem = String(localized: "Could not save the list of machines: \(error.localizedDescription)")
        }
    }

    /// The page that was showing when the app last quit, if it is still there; otherwise the first machine.
    var lastPage: Page? {
        let kept = UserDefaults.standard.string(forKey: Settings.page).flatMap(Page.init(stored:))
        if case .machine(let id) = kept, !machines.contains(where: { $0.id == id }) {
            return machines.first.map { .machine($0.id) }
        }
        return kept ?? machines.first.map { .machine($0.id) }
    }

    func update(_ machine: Machine) {
        guard let index = machines.firstIndex(where: { $0.id == machine.id }), machines[index] != machine else { return }
        machines[index] = Self.keptIfKept(machine, before: machines[index])
        save()
    }

    /// `machine` without the mark of one made to be thrown away, unless it is that still and was (`before`) all along.
    /// Once kept, it is to stay so: with the mark left on, discarding the changes of one run would delete its disk.
    nonisolated static func keptIfKept(_ machine: Machine, before: Machine? = nil) -> Machine {
        guard machine.throwaway != nil, !machine.isThrowaway || before.map({ !$0.isThrowaway }) ?? false else { return machine }
        var kept = machine
        kept.throwaway = nil
        return kept
    }

    @discardableResult
    func add(disk: URL) -> UUID? {
        if let listed = machines.first(where: { $0.disk == disk.path }) { return listed.id }
        // A machine writes over its disk, so only what is plainly a raw disk image is taken for one.
        guard Self.diskEndings.contains(disk.pathExtension.lowercased()), !Self.isPacked(disk) else {
            problem = String(localized: """
                \(disk.lastPathComponent) is not a disk notvm can use. It takes .img, .raw and .ndisk files, and \
                copies qcow2 and VMDK disks into one of its own.
                """)
            return nil
        }
        // The person's own name for the file, and so the machine's.
        let name = disk.deletingPathExtension().lastPathComponent
        let system = Machine.System.guess(from: name)
        let machine = Machine(name: unusedName(name), system: system, disk: disk.path)
        machines.append(machine)
        save()
        return machine.id
    }

    /// `base`, or with the first number that no machine's name has yet.
    func unusedName(_ base: String) -> String {
        MachineNaming.defaultName(base: base, existing: machines.map(\.name))
    }

    /// List a machine that was taken off again, exactly as it was and under the same number, at `index` (or the end if
    /// the list is shorter now). The number matters: ssh keys the machine's host key by it. Not when its number or its
    /// disk is listed already. What `remove` deleted of it (its screen picture, traffic capture, hardware names, launch
    /// record and logs) is not brought back; the app makes each of those again when the machine next runs.
    @discardableResult
    func reinsert(_ machine: Machine, at index: Int) -> Bool {
        guard !machines.contains(where: { $0.id == machine.id || $0.disk == machine.disk }) else { return false }
        machines.insert(Self.keptIfKept(machine), at: max(0, min(index, machines.count)))
        save()
        return true
    }

    private static let diskEndings = ["img", "raw", "ndisk"]

    /// Whether the file is a qcow2 or VMDK disk, which a machine gets a copy of: by its name, or by what it holds
    /// when it is called a raw one (cloud images that are qcow2 are often .img).
    nonisolated static func isForeign(_ disk: URL) -> Bool {
        let ending = disk.pathExtension.lowercased()
        if ["qcow2", "qcow", "vmdk"].contains(ending) { return true }
        guard ["img", "raw"].contains(ending), let file = try? FileHandle(forReadingFrom: disk) else { return false }
        defer { try? file.close() }
        let head = (try? file.read(upToCount: 4)) ?? Data()
        return head == Data([0x51, 0x46, 0x49, 0xfb]) || head == Data("KDMV".utf8)
    }

    /// A machine for a disk the user chose: the file itself if it is a raw one or notvm's own, and a copy if it is
    /// another program's, which shows once it is made. False if it is neither.
    @discardableResult
    func use(disk: URL) -> Bool {
        if !machines.contains(where: { $0.disk == disk.path }), Self.isForeign(disk) {
            Task { if let id = await importDisk(disk) { page = .machine(id) } }
            return true
        }
        guard let id = add(disk: disk) else { return false }
        page = .machine(id)
        return true
    }

    /// A machine whose disk is a copy of the one in `image`, made by `notvm img import`, which leaves the file as it
    /// was. The disk is made as large as `gigabytes`, or a new machine's size, if the image holds less.
    func importDisk(
        _ image: URL, name: String? = nil, system: Machine.System? = nil, gigabytes: Int? = nil,
        model: String? = Settings.newModel
    ) async -> UUID? {
        var machine = Machine(name: name ?? MachineNaming.base(forImage: image.lastPathComponent), system: system ?? .guess(from: image.lastPathComponent), disk: "")
        // macOS machines are made by another engine, from a restore file.
        if machine.system == .macos { machine.system = .linux }
        (machine.cpus, machine.memoryGB) = (Settings.newCPUs, Settings.newMemory)
        if let model {
            machine.identity = Identity(model: model)
            (machine.cpus, machine.memoryGB) = Settings.newSize(for: model)
        }
        let disk = disks.appendingPathComponent("\(machine.id.uuidString).img")
        let picked = gigabytes ?? newDiskGigabytes
        // With no size picked, an image may still fit where the usual disk does not: it is then taken in as it is.
        let refused = diskVolume.refusal(picked)
        if let refused, gigabytes != nil {
            problem = refused
            return nil
        }
        let message = String(localized: "Copying \(image.lastPathComponent)…")
        working.append(message)
        defer { finished(message) }
        do {
            try FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
        } catch {
            problem = String(localized: "Could not make the disk: \(error.localizedDescription)")
            return nil
        }
        guard await tool(["img", "import", image.path, disk.path]) != nil else {
            // What there was room for of a copy that did not finish.
            try? FileManager.default.removeItem(at: disk)
            return nil
        }
        // Told only for an image that fits in what was picked. A larger one may be an old disk of notvm's own, whose
        // system saw 500 GB: with nothing said it is shown that, or all of the file if that is more.
        let asked = UInt64(picked) << 30
        let held = (try? disk.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(UInt64.init) ?? 0
        var failed: String?
        if refused == nil, held < asked {
            let volume = diskVolume
            coming[disk.path] = asked
            failed = await lengthening(disk, to: asked, on: volume)
            coming[disk.path] = nil
        }
        if let failed {
            // The disk is whole, only not as large as was asked.
            try? FileHandle(forWritingTo: disk).truncate(atOffset: held)
            problem = String(localized: "Could not make the disk bigger: \(failed)")
        } else if refused == nil, held <= asked {
            machine.diskBytes = asked
        }
        machine.disk = disk.path
        // Once the copy is made: another image copied at the same time may have taken the name by now.
        if name == nil { machine.name = unusedName(machine.name) }
        machines.append(machine)
        save()
        return machine.id
    }

    /// Give `machine` the disk the user chose as its second one, or say why not: the machine writes to it as a raw
    /// disk, which would destroy another program's image.
    func secondDisk(_ file: URL, for machine: inout Machine) {
        guard !Self.isForeign(file), !Self.isPacked(file) else {
            problem = String(localized: """
                \(file.lastPathComponent) cannot be a second disk as it is. Copy the disk out of a qcow2 or VMDK \
                image first, with “notvm img import”.
                """)
            return
        }
        machine.secondDisk = file.path
    }

    /// Whether the file is another program's kind of disk, whatever it is called: qcow2, VMDK, VHD or VHDX.
    private static func isPacked(_ disk: URL) -> Bool {
        guard let file = try? FileHandle(forReadingFrom: disk) else { return false }
        defer { try? file.close() }
        let head = (try? file.read(upToCount: 32)) ?? Data()
        return ["QFI\u{FB}", "KDMV", "# Disk DescriptorFile", "COWD", "conectix", "vhdxfile"].contains { magic in
            head.starts(with: magic.unicodeScalars.map { UInt8($0.value) })
        }
    }

    /// The installer the welcome chose, which only the first form after it is given.
    func takePreferredInstaller() -> String? {
        defer { preferredInstaller = nil }
        return preferredInstaller
    }

    /// A machine with an empty disk of `gigabytes`, which takes up space only as it is written to. It passes for
    /// `model`, one of `Model.all`; a macOS machine is a Mac whatever it is told.
    func create(
        name: String, system: Machine.System, gigabytes: Int, installer: URL?, model: String? = Settings.newModel
    ) -> UUID? {
        var machine = Machine(name: name, system: system, disk: "")
        (machine.cpus, machine.memoryGB) = (Settings.newCPUs, Settings.newMemory)
        if system != .macos, let model {
            machine.identity = Identity(model: model)
            (machine.cpus, machine.memoryGB) = Settings.newSize(for: model)
        }
        let disk = disks.appendingPathComponent("\(machine.id.uuidString).img")
        let volume = diskVolume
        if let why = volume.refusal(gigabytes) {
            problem = why
            return nil
        }
        do {
            try FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
            try Data().write(to: disk, options: .withoutOverwriting)
            // At once where it takes no time; otherwise below, away from the main thread.
            if volume.sparse { try lengthenDisk(disk, UInt64(gigabytes) << 30, true) }
        } catch {
            try? FileManager.default.removeItem(at: disk)
            problem = String(localized: "Could not make the disk: \(error.localizedDescription)")
            return nil
        }
        machine.disk = disk.path
        machine.installer = installer?.path
        // A Mac's disk is as large as its file, which is all `notvm-mac` goes by.
        if system != .macos { machine.diskBytes = UInt64(gigabytes) << 30 }
        // With the graphics adapter, OpenBSD goes on writing to the screen the firmware set up once that is no longer
        // the one shown, and its installer is never seen.
        if let installer, Machine.System.isOpenBSD(installer.lastPathComponent) { machine.graphics = false }
        machines.append(machine)
        save()
        if !volume.sparse { fill(machine, to: UInt64(gigabytes) << 30, on: volume) }
        return machine.id
    }

    /// What the volume under a folder is like; tests answer for it.
    @ObservationIgnored var volumeHolding: @MainActor (URL) -> DiskVolume = { DiskVolume.holding($0) }

    /// How a disk is made as long as it is to be; tests answer for it.
    @ObservationIgnored var lengthenDisk: @Sendable (URL, UInt64, Bool) throws -> Void = {
        try DiskVolume.lengthen($0, to: $1, sparse: $2)
    }

    /// The disks that take their whole size at once and are still being made.
    @ObservationIgnored private var making: [UUID: Task<Bool, Never>] = [:]

    /// The disks being made longer away from the main thread, and how long each is to be.
    @ObservationIgnored var coming: [String: UInt64] = [:]

    /// Wait until the disk of a new machine is there. False if it could not be made, and the machine is gone again.
    func diskMade(_ id: UUID) async -> Bool {
        guard let task = making[id] else { return true }
        return await task.value
    }

    private func fill(_ machine: Machine, to bytes: UInt64, on volume: DiskVolume) {
        let id = machine.id
        activity[id] = String(localized: "Making disk…")
        coming[machine.disk] = bytes
        making[id] = Task {
            let failed = await lengthening(URL(fileURLWithPath: machine.disk), to: bytes, on: volume)
            (activity[id], making[id], coming[machine.disk]) = (nil, nil, nil)
            guard let failed else { return true }
            try? FileManager.default.removeItem(atPath: machine.disk)
            if let listed = machines.first(where: { $0.id == id }) { forget(listed, trial: listed.isThrowaway) }
            problem = String(localized: "Could not make the disk: \(failed)")
            return false
        }
    }

    /// Where fetched installer images are kept.
    var installers: URL { store.deletingLastPathComponent().appendingPathComponent("Installers") }

    var disks: URL { store.deletingLastPathComponent().appendingPathComponent("Disks") }

    /// Make an empty second drive of `gigabytes` for `machine`, in the library's disk folder, and give it to it. It
    /// takes up room on the Mac only as the machine fills it.
    func addSecondDisk(to machine: Machine, gigabytes: Int) {
        guard !busy.contains(machine.id) else { return }
        try? FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
        let file = freeDataDisk(for: machine.name, ending: "ndisk")
        activity[machine.id] = String(localized: "Making disk…")
        Task {
            defer { activity[machine.id] = nil }
            guard await tool(["img", "create", file.path, "--size", String(gigabytes)]) != nil,
                  var changed = machines.first(where: { $0.id == machine.id }) else { return }
            changed.secondDisk = file.path
            update(changed)
        }
    }

    /// The names given out by `freeDataDisk`, whose files may still be being made: two at once must not get one name, as
    /// the one that fails takes its files away again.
    @ObservationIgnored private var promised: Set<String> = []

    /// A name in the library's disk folder for the second disk of the machine called `name`, with nothing there yet.
    private func freeDataDisk(for name: String, ending: String) -> URL {
        // A machine's name may hold what a file's cannot, and a leading dot would hide the disk.
        var plain = name.replacingOccurrences(of: "/", with: "-")
        while plain.hasPrefix(".") { plain.removeFirst() }
        func file(_ base: String) -> URL {
            disks.appendingPathComponent(ending.isEmpty ? base : "\(base).\(ending)")
        }
        var found = file("\(plain) data")
        var n = 2
        while Self.exists(found) || promised.contains(found.path.lowercased()) {
            found = file("\(plain) data \(n)")
            n += 1
        }
        promised.insert(found.path.lowercased())
        return found
    }

    /// Whether the file is one of those in the library's disk folder, not merely a link there to one elsewhere.
    private func isInDisks(_ path: String) -> Bool {
        URL(fileURLWithPath: path).resolvingSymlinksInPath().deletingLastPathComponent().path
            == disks.resolvingSymlinksInPath().path
    }

    /// The other machines that have `machine`'s second disk, as their disk or their second one.
    func alsoUsingSecondDisk(of machine: Machine) -> [Machine] {
        guard let second = machine.secondDisk else { return [] }
        let path = Self.standardized(second)
        return machines.filter { other in
            other.id != machine.id
                && [other.disk, other.secondDisk].contains { $0.map(Self.standardized) == path }
        }
    }

    private static func standardized(_ path: String) -> String {
        URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
    }

    /// Run `notvm snapshot`, which knows what belongs to a machine: its disk, UEFI variables and TPM.
    func snapshotTool(_ arguments: [String], quietly: ((String) -> Void)? = nil) async -> String? {
        await tool(["snapshot"] + arguments, quietly: quietly)
    }

    /// Run the notvm command line with `arguments`, away from the main thread. What it prints, or nil (and the
    /// problem shown) when it fails.
    private func tool(_ arguments: [String], quietly: ((String) -> Void)? = nil) async -> String? {
        await run(binary, arguments, quietly: quietly)
    }

    /// Run `program` with `arguments`, away from the main thread. What it prints, or nil when it fails, with why given to
    /// `quietly`, or shown as the problem when there is none.
    private func run(_ binary: URL, _ arguments: [String], quietly: ((String) -> Void)? = nil) async -> String? {
        func fail(_ why: String) {
            if let quietly { quietly(why) } else { problem = why }
        }
        guard let (status, out, err) = await Self.execute(binary, arguments) else {
            fail(fromCheckout ? String(localized: "Could not run \(binary.path). Build notvm first (see the README).")
                : String(localized: "Part of notvm is missing. Download notvm again."))
            return nil
        }
        if status != 0 {
            let said = err.trimmingCharacters(in: .whitespacesAndNewlines)
            fail(said.hasPrefix("notvm: ") ? Self.sentence(said) : said)
            return nil
        }
        return out
    }

    /// The name of the settings inside an exported machine.
    nonisolated static let exportedSettings = "notvm-machine.json"

    /// The second disk an export of `machine` takes with it: one the library keeps, as a file of its own, whose name
    /// is free in the archive. One from elsewhere could be any size and on any drive.
    private func exportedSecondDisk(of machine: Machine) -> URL? {
        guard let second = machine.secondDisk, isInDisks(second) else { return nil }
        let file = URL(fileURLWithPath: second)
        let main = URL(fileURLWithPath: machine.disk).lastPathComponent
        let taken = ([""] + Self.exportedBeside).map { main + $0 } + [Self.exportedSettings]
        let name = file.lastPathComponent
        guard Self.isPlainFile(file), !name.hasPrefix("."),
              !taken.contains(where: { $0.caseInsensitiveCompare(name) == .orderedSame }) else { return nil }
        return file
    }

    /// What an export of `machine` cannot take with it, each as the question before it says it. None, mostly.
    func exportWarnings(for machine: Machine) -> [String] {
        var warnings: [String] = []
        if isSuspended(machine) {
            warnings.append(String(localized:
                "The saved state is not included. The machine will start as if its power had been cut."))
        }
        if let second = machine.secondDisk, exportedSecondDisk(of: machine) == nil {
            let path = (second as NSString).abbreviatingWithTildeInPath
            warnings.append(String(localized: "The second disk at \(path) is not included."))
        }
        // The serial numbers of a copy are its own, and typed names are not carried at all.
        if machine.system != .macos,
           machine.stealth == true || (machine.identity != nil && machine.identity != Identity()) {
            warnings.append(String(localized: "This machine uses its own hardware names. The copy may see different hardware."))
        }
        return warnings
    }

    /// Put everything a machine is into one file that notvm on another Mac can open: its disk, what is kept beside it
    /// (UEFI variables, TPM, hardware identity, setup screen choices, a Mac's model files), a second disk the library
    /// keeps, and its settings. Empty parts of a disk stay empty in the file. True once the file is there; a try that
    /// fails leaves whatever was at `file` as it was.
    @discardableResult
    func export(_ machine: Machine, to file: URL) async -> Bool {
        guard !running.contains(machine.id), activity[machine.id] == nil else { return false }
        activity[machine.id] = String(localized: "Exporting…")
        defer { activity[machine.id] = nil }
        let disk = URL(fileURLWithPath: machine.disk)
        let second = exportedSecondDisk(of: machine)
        if let second {
            // A disk in use is changing as it is read.
            if Self.inUse(second.path) {
                problem = String(localized: "The second disk is in use by a running machine. Shut that machine down first.")
                return false
            }
        }
        for (part, refusal) in [
            (disk, String(localized: "This disk is kept on top of another image, which would be left behind. Duplicate the machine with “notvm img convert” first.")),
            (second, String(localized: "The second disk is kept on top of another image, which would be left behind. Make it a disk of its own with “notvm img convert” first.")),
        ] where machine.system != .macos && part?.pathExtension.lowercased() == "ndisk" {
            guard let part, let info = await tool(["img", "info", part.path]) else { return false }
            if info.contains("on top of") {
                problem = refusal
                return false
            }
        }
        var settings = machine
        settings.disk = disk.lastPathComponent
        // Files of this Mac's, which another has not got.
        (settings.installer, settings.share, settings.advanced.profile) = (nil, nil, nil)
        settings.secondDisk = second?.lastPathComponent
        let staging = FileManager.default.temporaryDirectory.appendingPathComponent("notvm-export-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: staging) }
        // Made somewhere else and moved into place only when it is whole, on the same volume so that the move is one step.
        var room: URL?
        defer { if let room { try? FileManager.default.removeItem(at: room) } }
        let made: URL
        do {
            try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
            try JSONEncoder().encode(settings).write(to: staging.appendingPathComponent(Self.exportedSettings))
            let near = try FileManager.default.url(
                for: .itemReplacementDirectory, in: .userDomainMask,
                appropriateFor: file.deletingLastPathComponent(), create: true)
            room = near
            made = near.appendingPathComponent(file.lastPathComponent)
        } catch {
            problem = Self.exportFailure(machine.name, error, keeping: Self.exists(file))
            return false
        }
        func beside(_ disk: URL) -> [String] {
            Self.exportedBeside.map { disk.lastPathComponent + $0 }.filter {
                FileManager.default.fileExists(atPath: disk.deletingLastPathComponent().appendingPathComponent($0).path)
            }
        }
        // "./" so that a name that starts with a dash is a file for tar, never an option of it. -L so that a disk that
        // is a link goes in as what it points at, which an import can open.
        var arguments = ["-c", "-L", "-f", made.path, "-C", staging.path, "./" + Self.exportedSettings]
        for part in [disk, second].compactMap({ $0 }) {
            arguments += ["-C", part.deletingLastPathComponent().path, "./" + part.lastPathComponent]
            arguments += beside(part).map { "./" + $0 }
        }
        let ran = await Self.execute(URL(fileURLWithPath: "/usr/bin/tar"), arguments)
        guard let ran, ran.0 == 0 else {
            problem = Self.exportFailure(machine.name, saying: ran?.2 ?? "tar", keeping: Self.exists(file))
            return false
        }
        do {
            if Self.exists(file) {
                _ = try FileManager.default.replaceItemAt(file, withItemAt: made)
            } else {
                try FileManager.default.moveItem(at: made, to: file)
            }
        } catch {
            problem = Self.exportFailure(machine.name, error, keeping: Self.exists(file))
            return false
        }
        return true
    }

    /// Whether `error` says that a volume has no room left. Its own words for that name the wrong file.
    nonisolated static func saysFull(_ error: Error) -> Bool {
        var error: NSError? = error as NSError
        while let now = error {
            if now.domain == NSCocoaErrorDomain && now.code == NSFileWriteOutOfSpaceError { return true }
            if now.domain == NSPOSIXErrorDomain && [ENOSPC, EDQUOT].contains(Int32(now.code)) { return true }
            error = now.userInfo[NSUnderlyingErrorKey] as? NSError
        }
        return false
    }

    nonisolated static func exportFailure(_ name: String, _ error: Error, keeping: Bool) -> String {
        exportFailure(name, saying: saysFull(error) ? "No space left" : error.localizedDescription, keeping: keeping)
    }

    /// Why an export did not work, in words, and that an earlier one is still there when one is.
    nonisolated static func exportFailure(_ name: String, saying complaint: String, keeping: Bool) -> String {
        let full = complaint.contains("No space left") || complaint.contains("Disk quota exceeded")
        let why = full ? String(localized: "There is not enough room to export “\(name)”.")
            : String(localized: "Could not export “\(name)”: \(sentence(complaint))")
        return keeping ? why + " " + String(localized: "The file already there was not changed.") : why
    }

    /// What is kept beside a disk that goes into an export with it, and is taken from one that is imported.
    private nonisolated static let exportedBeside = [".nvram", ".tpm", ".identity", ".setup"] + macFiles

    /// A machine from a file that `export` made, with its files kept among the app's disks.
    func importMachine(from file: URL) async -> UUID? {
        let message = String(localized: "Opening \(file.lastPathComponent)…")
        working.append(message)
        defer { finished(message) }
        try? FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
        // On the same volume as where the files end up, so that moving them copies nothing.
        let staging = disks.appendingPathComponent(".import-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: staging) }
        try? FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
        // Where nothing is sparse, all that the archive holds is set aside as it is unpacked.
        let volume = diskVolume
        if !volume.sparse, let holds = await Self.unpackedSize(file), let free = volume.free, holds > free {
            let (needs, has) = ((holds + (1 << 30) - 1) >> 30, max(0, free >> 30))
            problem = String(localized: """
                \(file.lastPathComponent) needs \(needs) GB on “\(volume.name)”, which has \(has) GB free. This kind of \
                drive (\(volume.format)) sets aside the whole disk at once. Free up room.
                """)
            return nil
        }
        // tar refuses names that climb out of the folder or start at the root.
        guard await run(URL(fileURLWithPath: "/usr/bin/tar"), ["-x", "-f", file.path, "-C", staging.path]) != nil else {
            return nil
        }
        let refused = String(localized: "\(file.lastPathComponent) is not a machine exported by notvm.")
        // A bare name of a file in the archive, never a way to somewhere else.
        func bare(_ name: String) -> Bool { !name.isEmpty && !name.contains("/") && !name.hasPrefix(".") }
        guard let data = try? Data(contentsOf: staging.appendingPathComponent(Self.exportedSettings)),
              let decoded = try? JSONDecoder().decode(Machine.self, from: data),
              bare(decoded.disk), decoded.secondDisk.map({ bare($0) && $0 != decoded.disk }) ?? true else {
            problem = refused
            return nil
        }
        // What the archive holds is not to be trusted: not what it says the machine may open, and not what its files
        // are. A link in place of a disk would have the machine write over whatever it points at.
        let parts = [decoded.disk, decoded.secondDisk].compactMap { $0 }
        // No file may be both a disk and something of the other one's, or one of them would be found missing. The Mac
        // takes names that differ only in case for the same file.
        let claimed = parts.flatMap { name in ([""] + Self.exportedBeside).map { (name + $0).lowercased() } }
        guard Set(claimed).count == claimed.count else {
            problem = refused
            return nil
        }
        for name in parts {
            for suffix in [""] + Self.exportedBeside {
                let from = staging.appendingPathComponent(name + suffix)
                // A disk has to be there; the rest only if there is something by its name.
                guard Self.isPlainFile(from) || (!suffix.isEmpty && !Self.exists(from)) else {
                    problem = refused
                    return nil
                }
            }
        }
        if let name = decoded.secondDisk {
            let second = staging.appendingPathComponent(name)
            // The machine writes to it as a raw disk, which would destroy another program's image.
            guard !Self.isForeign(second), !Self.isPacked(second) else {
                problem = refused
                return nil
            }
        }
        // A disk on top of another image would have the machine read whatever file of this Mac's it names.
        for name in parts where decoded.system != .macos && (name as NSString).pathExtension.lowercased() == "ndisk" {
            guard let info = await tool(["img", "info", staging.appendingPathComponent(name).path]) else { return nil }
            guard !info.contains("on top of") else {
                problem = String(localized: "\(file.lastPathComponent) holds a disk on top of another image, which notvm does not open.")
                return nil
            }
        }
        var machine = decoded.imported()
        machine.id = UUID()
        machine.name = unusedName(machine.name)
        func ending(_ name: String) -> String {
            let named = (name as NSString).pathExtension
            return Self.diskEndings.contains(named) ? named : "img"
        }
        let disk = disks.appendingPathComponent(machine.id.uuidString).appendingPathExtension(ending(decoded.disk))
        var moves = [(decoded.disk, disk)]
        if let second = decoded.secondDisk {
            let kept = freeDataDisk(for: machine.name, ending: ending(second))
            moves.append((second, kept))
            machine.secondDisk = kept.path
        }
        var made: [String] = []
        do {
            for (name, place) in moves {
                for suffix in [""] + Self.exportedBeside {
                    let from = staging.appendingPathComponent(name + suffix)
                    guard Self.isPlainFile(from) else { continue }
                    let to = place.path + suffix
                    if suffix == ".setup" {
                        // Written afresh from what is understood of it, never the archive's own bytes.
                        guard machine.system != .macos, let choices = SetupChoices.cleaned(at: from) else { continue }
                        try Data(choices.utf8).write(to: URL(fileURLWithPath: to), options: .withoutOverwriting)
                    } else {
                        try FileManager.default.moveItem(at: from, to: URL(fileURLWithPath: to))
                    }
                    made.append(to)
                }
            }
        } catch {
            for path in made { try? FileManager.default.removeItem(atPath: path) }
            problem = error.localizedDescription
            return nil
        }
        machine.disk = disk.path
        machines.append(machine)
        save()
        return machine.id
    }

    /// Whether something is there, a link included, which `fileExists` does not say of one that points nowhere.
    nonisolated static func exists(_ url: URL) -> Bool {
        var found = stat()
        return lstat(url.path, &found) == 0
    }

    /// Whether `url` is a file of its own: not a link, a folder or a device, and not another name for a file that is
    /// somewhere else too.
    nonisolated static func isPlainFile(_ url: URL) -> Bool {
        var found = stat()
        return lstat(url.path, &found) == 0 && found.st_mode & S_IFMT == S_IFREG && found.st_nlink == 1
    }

    /// What is plugged into the Mac's USB ports, for handing to a machine.
    func usbDevices() async -> [USBDevice] {
        guard !stillLife else { return [] }
        let binary = binary
        return await Task.detached {
            let process = Process()
            let output = Pipe()
            process.executableURL = binary
            process.arguments = ["--usb", "list"]
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            guard (try? process.run()) != nil else { return [] }
            let out = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            return USBDevice.list(from: String(decoding: out, as: UTF8.self))
        }.value
    }

    func loadSnapshots(_ machine: Machine, quietly: ((String) -> Void)? = nil) async {
        guard !stillLife else { return }
        // The disk of a running machine is locked, and the list does not need it.
        let list = await snapshotTool([machine.disk, "list"], quietly: quietly)
        // Not known, rather than none, when they cannot be read. The tool lists nothing, and does not fail, for a disk
        // that is not there, as on a drive that is unplugged.
        guard let list, !list.isEmpty || FileManager.default.fileExists(atPath: machine.disk) else {
            snapshots[machine.id] = nil
            return
        }
        let names = list.split(separator: "\n").map(String.init)
        snapshots[machine.id] = names
        let disk = machine.disk
        snapshotSizes[machine.id] = names.reduce(into: [:]) { sizes, name in
            sizes[name] = Self.snapshotSize(of: disk, named: name)
        }
        snapshotPictures[machine.id] = names.reduce(into: [:]) { pictures, name in
            pictures[name] = SnapshotPictures.image(disk: disk, name: name)
        }
    }

    /// `verb` is `save`, `restore` or `delete`. Says whether it was done.
    @discardableResult
    func snapshot(_ verb: String, _ name: String, of machine: Machine) async -> Bool {
        guard !running.contains(machine.id), activity[machine.id] == nil else { return false }
        activity[machine.id] = switch verb {
        case "restore": String(localized: "Restoring snapshot…")
        case "delete": String(localized: "Deleting snapshot…")
        default: String(localized: "Taking snapshot…")
        }
        // What is about to be thrown away is kept first, as one of the app's own snapshots, unless that is turned off.
        if verb == "restore", AutoSnapshots.beforeRisk, !(await autoSnapshot(machine, .restore, keeping: name)) {
            activity[machine.id] = nil
            return false
        }
        var flags: [String] = []
        if verb == "restore" {
            // The command line keeps what is there, unless that was just done above. A suspended machine's memory it
            // discards only when told: the question that was answered said so.
            if AutoSnapshots.beforeRisk, machine.hasControls, !stillLife { flags.append("--discard-current") }
            if isSuspended(machine) { flags.append("--discard-state") }
        }
        let done = await snapshotTool([machine.disk, verb, name] + flags)
        if done != nil, verb == "save" {
            keepPicture(for: machine, with: name)
            scheduledFailures[machine.id] = nil
        }
        if done != nil, verb == "delete" { SnapshotPictures.remove(disk: machine.disk, name: name) }
        if done != nil, verb == "restore" { lowerGrownSize(of: machine) }
        await loadSnapshots(machine)
        activity[machine.id] = nil
        return done != nil
    }

    /// A second machine with a copy of this one's disk. On APFS the copy takes no time and no space at first. A second
    /// disk that the library keeps is copied too; one from elsewhere is left out, as it could be any size and on any
    /// drive. When anything cannot be copied, nothing that was made is left and nothing is listed.
    func duplicate(_ machine: Machine) async -> UUID? {
        guard !running.contains(machine.id), activity[machine.id] == nil else { return nil }
        activity[machine.id] = String(localized: "Duplicating…")
        defer { activity[machine.id] = nil }
        var twin = machine
        twin.id = UUID()
        // A machine made from a template is a machine of its own, numbered after the template.
        if machine.template == true {
            twin.template = nil
            twin.startWithApp = nil
            twin.name = unusedName(machine.name)
        } else {
            twin.name = unusedName(String(localized: "\(machine.name) copy"))
        }
        // A copy is made to be kept.
        if twin.isThrowaway { twin.disposable = nil }
        twin.throwaway = nil
        twin.secondDisk = nil
        // The kind of a disk is told by its name, so the copy keeps the ending.
        let kind = URL(fileURLWithPath: machine.disk).pathExtension == "ndisk" ? "ndisk" : "img"
        twin.disk = disks.appendingPathComponent("\(twin.id.uuidString).\(kind)").path
        try? FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)

        /// What this call may make, which is all that a failure takes away again.
        var made: [String] = []
        func claim(_ disk: String) {
            made += ([""] + Self.besideDisk).map { disk + $0 }.filter { !Self.exists(URL(fileURLWithPath: $0)) }
        }
        func undo() {
            for path in made { try? FileManager.default.removeItem(atPath: path) }
        }
        claim(twin.disk)
        guard await copyDisk(machine.disk, to: twin.disk, of: machine.system) else {
            undo()
            return nil
        }
        if let second = machine.secondDisk, FileManager.default.fileExists(atPath: second), isInDisks(second) {
            let copy = freeDataDisk(for: twin.name, ending: URL(fileURLWithPath: second).pathExtension).path
            claim(copy)
            guard await copyDisk(second, to: copy, of: machine.system) else {
                undo()
                return nil
            }
            twin.secondDisk = copy
        }
        // What the setup screen of the machine was told goes with it, which `notvm snapshot` does not know of.
        let setup = machine.disk + ".setup"
        if machine.system != .macos, FileManager.default.fileExists(atPath: setup) {
            do {
                try FileManager.default.copyItem(atPath: setup, toPath: twin.disk + ".setup")
            } catch {
                problem = error.localizedDescription
                undo()
                return nil
            }
        }
        machines.append(twin)
        save()
        return twin.id
    }

    /// Copy a disk and what belongs to it to `to`, where there is nothing yet. False, with the problem said, if not.
    private func copyDisk(_ from: String, to: String, of system: Machine.System) async -> Bool {
        guard system == .macos else { return await snapshotTool([from, "duplicate", to]) != nil }
        let failed: String? = await Task.detached {
            do {
                // Copies on an APFS volume share their room until one is written to.
                for suffix in [""] + Self.macFiles where FileManager.default.fileExists(atPath: from + suffix) {
                    try FileManager.default.copyItem(atPath: from + suffix, toPath: to + suffix)
                }
                return nil
            } catch {
                return error.localizedDescription
            }
        }.value
        if let failed { problem = failed }
        return failed == nil
    }

    /// Take a machine off the list. Its disk stays where it is, unless the app made it and `trash` is asked for.
    func remove(_ id: UUID, trash: Bool = false) {
        // Not while its disk is being copied or restored, which would put the disk back.
        guard !running.contains(id), !busy.contains(id), let machine = machines.first(where: { $0.id == id }) else {
            return
        }
        // One that is too busy to answer is not counted as running, and holds its disk all the same.
        guard !(trash && owns(machine) && Self.inUse(machine.disk)) else {
            problem = String(localized: "The disk of “\(machine.name)” is in use, so it was not moved to the Trash. Shut the machine down first.")
            return
        }
        // Asked before anything goes, while the machine is still listed.
        let second = trash && trashesSecondDisk(of: machine) ? machine.secondDisk : nil
        if trash && owns(machine) {
            do {
                // The disk, and what is kept beside it.
                if FileManager.default.fileExists(atPath: machine.disk) {
                    try moveToTrash(URL(fileURLWithPath: machine.disk))
                }
            } catch {
                problem = String(localized: "Could not move the disk to the Trash: \(error.localizedDescription)")
                return
            }
        }
        if trash && owns(machine) {
            // With the disk gone, what was kept beside it follows. One that will not go is no reason to stay listed.
            for suffix in Self.besideDisk {
                try? moveToTrash(URL(fileURLWithPath: machine.disk + suffix))
            }
        }
        if let second {
            do {
                try moveToTrash(URL(fileURLWithPath: second))
                try? moveToTrash(URL(fileURLWithPath: second + ".identity"))
            } catch {
                // The machine's own disk has gone, so it is unlisted all the same.
                problem = String(localized: "Could not move the second disk to the Trash: \(error.localizedDescription)")
            }
        }
        forget(machine)
    }

    /// What is kept beside a disk.
    private static let besideDisk = [".nvram", ".tpm", ".identity", ".setup", ".suspend", ".snapshots"] + macFiles

    /// When the file was last written to, in seconds since 1970.
    private nonisolated static func written(_ path: String) -> Int? {
        var found = stat()
        return lstat(path, &found) == 0 ? found.st_mtimespec.tv_sec : nil
    }

    /// Whether a throwaway machine is still nothing but a trial of an image, with nothing in it to lose. It runs on a
    /// copy of its disk, so the disk itself is as empty as it was made: one that takes room, and has been written to
    /// since, has been used as an ordinary machine's. Any sign that the person has made it theirs counts against it, as does what cannot be told.
    func isUntouchedTrial(_ machine: Machine) -> Bool {
        guard machine.isThrowaway, machine.template != true, machine.startWithApp != true, machine.pinned != true,
              machine.secondDisk == nil, machine.notes?.isEmpty ?? true, machine.tags?.isEmpty ?? true else { return false }
        // Renamed, or its settings changed, since it was started.
        if let started = launchRecord(of: machine.id),
           started.name != machine.name || Self.hardwareDiffers(started, now: machine) { return false }
        for kept in [".suspend", ".snapshots"] where Self.exists(URL(fileURLWithPath: machine.disk + kept)) { return false }
        var found = stat()
        guard lstat(machine.disk, &found) == 0, found.st_mode & S_IFMT == S_IFREG else { return false }
        if found.st_blocks == 0 || machine.trialDiskMade == found.st_mtimespec.tv_sec { return true }
        // One whose disk was never finished was never started. Looked at all the same, for a run that left no record.
        return machine.trialDiskMade == 0 && launchRecord(of: machine.id) == nil && Self.startsEmpty(machine.disk)
    }

    /// Whether the first megabyte, where a system or a file system says what it is, is all zeros.
    private nonisolated static func startsEmpty(_ path: String) -> Bool {
        guard let file = try? FileHandle(forReadingFrom: URL(fileURLWithPath: path)),
              let head = try? file.read(upToCount: 1 << 20) else { return false }
        try? file.close()
        return head.allSatisfy { $0 == 0 }
    }

    /// Delete a throwaway machine with its disk: the app made every file of it. One that may be more than a trial by now
    /// is kept instead, and is no longer one to throw away.
    private func discard(_ machine: Machine) {
        guard isUntouchedTrial(machine) else {
            if let index = machines.firstIndex(where: { $0.id == machine.id }) {
                machines[index].throwaway = nil
                save()
            }
            return
        }
        if owns(machine) {
            for suffix in [""] + Self.besideDisk where Self.exists(URL(fileURLWithPath: machine.disk + suffix)) {
                // Seen above to have nothing on it: in the Trash, trials would only pile up.
                try? FileManager.default.removeItem(atPath: machine.disk + suffix)
            }
        }
        let id = machine.id
        running.remove(id)
        sticksMayBeIn.remove(id)
        dismissStickNotices(of: id)
        (statuses[id], since[id], usage[id], history[id], consoles[id], pictures[id], gone[id]) =
            (nil, nil, nil, nil, nil, nil, nil)
        forget(machine, trial: true)
    }

    /// Take a machine off the list, with what the app itself kept about it. `trial` is one that was thrown away.
    private func forget(_ machine: Machine, trial: Bool = false) {
        let id = machine.id
        // Its screen, traffic, names and consoles.
        for kept in [picture(of: id), capture(of: id), identityFile(of: id), launched(id)] + logFiles(of: id) {
            try? FileManager.default.removeItem(at: kept)
        }
        (readPictures[id], consoleLooks[id]) = (nil, nil)
        machines.removeAll { $0.id == id }
        // The copy of an image made for it, unless a duplicate of it still uses that.
        if let installer = machine.installer,
           URL(fileURLWithPath: installer).deletingLastPathComponent().standardizedFileURL
               == throwaways.standardizedFileURL,
           !machines.contains(where: { $0.installer == installer }) {
            let copy = URL(fileURLWithPath: installer)
            // A stick can be written to, so that of a machine that was kept may hold work.
            if trial { try? FileManager.default.removeItem(at: copy) } else { try? moveToTrash(copy) }
        }
        if page == .machine(id) { page = machines.first.map { .machine($0.id) } }
        save()
    }

    /// Delete the throwaway machines that were left running and have since powered off. Ones started here are dealt
    /// with as their processes end.
    func sweepThrowaways(alive: Set<UUID>) {
        for machine in machines where machine.isThrowaway {
            let id = machine.id
            if processes[id] != nil || alive.contains(id) || making[id] != nil {
                gone[id] = nil
                continue
            }
            // For long enough that one restarting, which does not answer for a moment, is not taken for one that is off.
            gone[id, default: 0] += 1
            if gone[id]! >= 10 { discard(machine) }
        }
    }

    /// Whether "Move Disk to Trash" takes the second disk too: one among the library's disks, which no other machine
    /// has and nothing is using. One from elsewhere is the person's own.
    func trashesSecondDisk(of machine: Machine) -> Bool {
        guard owns(machine), let second = machine.secondDisk, isInDisks(second),
              FileManager.default.fileExists(atPath: second) else { return false }
        return alsoUsingSecondDisk(of: machine).isEmpty && !Self.inUse(second)
    }

    /// What `notvm-mac` keeps beside a disk: the machine's boot memory, model and number.
    nonisolated static let macFiles = [".aux", ".hardware", ".machine"]

    /// Whether the app made the disk, rather than being pointed at it, and no other machine has it, as its disk or its
    /// second one.
    func owns(_ machine: Machine) -> Bool {
        URL(fileURLWithPath: machine.disk).deletingLastPathComponent().standardizedFileURL == disks.standardizedFileURL
            && machines.filter { $0.disk == machine.disk }.count == 1
            && !machines.contains { $0.secondDisk.map(Self.standardized) == Self.standardized(machine.disk) }
    }

    func move(_ from: IndexSet, to: Int) {
        machines.move(fromOffsets: from, toOffset: to)
        save()
    }

    /// Files dropped on the window: one installer image is asked about, several get a machine each, and anything
    /// else is a disk.
    @discardableResult
    func accept(_ urls: [URL]) -> Bool {
        // A notice's picture let go of over the window it came from is not a file to make a machine of.
        let files = urls.filter { !$0.hasDirectoryPath && !$0.path.hasPrefix(shots.path + "/") }
        // An .img may be either; one already listed as a machine's disk is plainly that.
        if files.count == 1, let file = files.first, ["iso", "img"].contains(file.pathExtension.lowercased()),
           !Self.isForeign(file), !machines.contains(where: { $0.disk == file.path }) {
            trying = file
            return true
        }
        var taken = false
        for url in files {
            if url.pathExtension.lowercased() == "notvm" {
                Task { if let id = await importMachine(from: url) { page = .machine(id) } }
                taken = true
            } else if ["iso", "ipsw"].contains(url.pathExtension.lowercased()) {
                if keep(installer: url) != nil { taken = true }
            } else if use(disk: url) {
                taken = true
            }
        }
        return taken
    }

    /// A machine that lasts, with an empty disk and the image in its drive.
    @discardableResult
    func keep(installer url: URL) -> UUID? {
        let name = unusedName(MachineNaming.base(forImage: url.lastPathComponent))
        let system = Machine.System.guess(from: url.lastPathComponent)
        guard let id = create(name: name, system: system, gigabytes: newDiskGigabytes, installer: url) else {
            return nil
        }
        page = .machine(id)
        return id
    }

    /// Where the copies of images that throwaway machines are given are kept.
    var throwaways: URL { store.deletingLastPathComponent().appendingPathComponent("Throwaways") }

    /// Start an image in a machine that is deleted, with its disk, when it powers off. The image itself is left as it
    /// was: a CD cannot be written to, and anything else the machine is given a copy of.
    @discardableResult
    func tryOut(_ image: URL) async -> UUID? {
        var drive = image
        // A trial runs on a copy of its disk. Where a disk takes its whole size at once, so does the copy, and both are
        // written in full before the machine starts: a small one, then, and room for the two.
        let volume = diskVolume
        let gigabytes = volume.sparse ? newDiskGigabytes : min(newDiskGigabytes, 16)
        let taken = volume.sparse ? gigabytes : gigabytes * 2
        // The copy of an image that is not a CD is on the same drive as the disk, and takes its room first.
        let copied = image.pathExtension.lowercased() == "iso" ? 0
            : (try? image.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(Int64.init) ?? 0
        if let why = volume.refusal(gigabytes, needing: Int64(taken) << 30 + copied) {
            problem = why
            return nil
        }
        if image.pathExtension.lowercased() != "iso" {
            guard !Self.isPacked(image) else {
                problem = String(localized: "\(image.lastPathComponent) is a packed disk image, not an installer.")
                return nil
            }
            let folder = throwaways
            let copy = folder.appendingPathComponent("\(UUID().uuidString).img")
            // On APFS a copy takes no time and no room at first, but from another drive it is a real one.
            let message = String(localized: "Copying \(image.lastPathComponent)…")
            working.append(message)
            let failed: String? = await Task.detached {
                do {
                    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                    try FileManager.default.copyItem(at: image, to: copy)
                    return nil
                } catch {
                    try? FileManager.default.removeItem(at: copy)
                    return error.localizedDescription
                }
            }.value
            finished(message)
            if let failed {
                problem = String(localized: "Could not copy the image: \(failed)")
                return nil
            }
            drive = copy
        }
        // Throwing away changes is notvm's own engine's, which a macOS machine does not run on.
        var system = Machine.System.guess(from: image.lastPathComponent)
        if system == .macos { system = .linux }
        let name = String(localized: "Trying \(image.deletingPathExtension().lastPathComponent)")
        guard let id = create(name: name, system: system, gigabytes: gigabytes, installer: drive),
              let index = machines.firstIndex(where: { $0.id == id }) else {
            if drive != image { try? FileManager.default.removeItem(at: drive) }
            return nil
        }
        // Marked as still being made: the app may end before the disk is there, when it takes room already.
        (machines[index].disposable, machines[index].throwaway, machines[index].trialDiskMade) = (true, true, 0)
        save()
        page = .machine(id)
        guard await diskMade(id), let index = machines.firstIndex(where: { $0.id == id }) else { return nil }
        machines[index].trialDiskMade = Self.written(machines[index].disk)
        save()
        // One that does not start has nothing to show, and the problem says why.
        if !launch(self, machines[index]) {
            if let machine = machines.first(where: { $0.id == id }) { discard(machine) }
            return nil
        }
        return id
    }

    /// Say at the foot of the window that `message` is being worked on, until `finished`.
    func beginWorking(_ message: String) { working.append(message) }

    /// Take one `message` off what is being worked on.
    func finished(_ message: String) {
        if let place = working.firstIndex(of: message) { working.remove(at: place) }
    }

    // MARK: - A running machine's screen and controls

    func picture(of id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).png")
    }

    func watch(_ on: Bool) {
        watchers = max(0, watchers + (on ? 1 : -1))
        if on { takePictures() }
    }

    /// Ask each running machine for a small picture of its screen, away from the main thread.
    private func takePictures() {
        let wanted = machines.filter { statuses[$0.id] != nil }.map { ($0.id, $0.disk, picture(of: $0.id)) }
        guard !wanted.isEmpty, !picturing, !stillLife else { return }
        picturing = true
        Task {
            for (id, disk, file) in wanted {
                guard await control(disk, "screenshot 960 \(file.path)", 2000) == "ok" else { continue }
                showPicture(await Task.detached { try? Data(contentsOf: file) }.value, of: id)
            }
            picturing = false
        }
    }

    /// Show what a machine's picture file holds. A screen on which nothing moved keeps the picture it has: a new one
    /// has everything that shows it decode and draw it again.
    func showPicture(_ file: Data?, of id: UUID) {
        guard let file, machines.contains(where: { $0.id == id }) else { return }
        if let last = readPictures[id], last.picture === pictures[id], last.file == file { return }
        guard let picture = NSImage(data: file) else { return }
        readPictures[id] = (file, picture)
        pictures[id] = picture
    }

    /// Ask a running machine for something, and say so if it cannot.
    /// The question goes away from the main thread, so a machine that is slow to answer cannot freeze the app.
    func ask(_ request: String, of id: UUID, within milliseconds: Int32 = 2000) async -> Bool {
        guard let machine = machines.first(where: { $0.id == id }) else { return false }
        let answer = await control(machine.disk, request, milliseconds)
        if answer == "ok" { return true }
        if let answer {
            alert(String(localized: "“\(machine.name)” could not do that"), Self.sentence(answer))
        } else {
            notResponding(machine.name)
        }
        return false
    }

    /// Puts one request to a machine's control socket, away from the main thread; tests answer for a machine.
    @ObservationIgnored var control: (_ disk: String, _ request: String, _ milliseconds: Int32) async -> String? = { disk, request, wait in
        await Task.detached { Control.ask(disk, request, within: wait) }.value
    }

    /// Put up `message` under a heading of its own.
    func alert(_ title: String, _ message: String) {
        problem = message
        problemTitle = title
        Self.log.error("\(title, privacy: .private)")
    }

    private func notResponding(_ name: String) {
        alert(String(localized: "“\(name)” is not responding"), String(localized: "Try again, or use Force Stop."))
    }

    /// Open the ports added to a running machine's forwarding since it started. Removed ones close when it next starts.
    /// A machine found running is first asked what it has open.
    @discardableResult
    func forwardNewPorts(of machine: Machine) -> Task<Void, Never>? {
        guard statuses[machine.id] != nil else { return nil }
        return Task {
            if forwarded[machine.id] == nil {
                guard let answer = await control(machine.disk, "ports", 1000),
                      let open = Control.ports(in: answer) else { return }
                forwarded[machine.id] = Set(open.map { "\($0.host):\($0.guest)" })
            }
            let new = machine.advanced.ports.filter { forwarded[machine.id]?.contains($0) != true }
            for ports in new where await ask("forward \(ports)", of: machine.id) {
                forwarded[machine.id, default: []].insert(ports)
            }
        }
    }

    /// Ask a machine found running which ports it has open: some may have been added since it started, which its
    /// launch record does not say.
    private func noteOpenPorts(of id: UUID) {
        guard forwarded[id] == nil, let machine = machines.first(where: { $0.id == id }),
              machine.canForwardPorts else { return }
        Task {
            guard let answer = await control(machine.disk, "ports", 1000), let open = Control.ports(in: answer),
                  forwarded[id] == nil, running.contains(id) else { return }
            forwarded[id] = Set(open.map { "\($0.host):\($0.guest)" })
        }
    }

    /// Whether settings were changed that the machine as it runs does not have, and so wait for its next start. Nil
    /// when it does not run, or when what it was started with is not known.
    func changesWaiting(_ machine: Machine) -> Bool? {
        guard running.contains(machine.id), let started = resumedWith[machine.id] ?? launchRecord(of: machine.id)
        else { return nil }
        // Ports added while it runs are open already; ones taken away stay open until it starts again.
        let open = forwarded[machine.id] ?? Set(started.advanced.ports)
        return open != Set(machine.advanced.ports) || Self.hardwareDiffers(started, now: machine)
    }

    /// Whether `now` has other hardware than the machine was started with. Port forwarding is left out, and a choice
    /// that was never made counts as the same as one that was made and undone.
    nonisolated static func hardwareDiffers(_ started: Machine, now: Machine) -> Bool {
        let (before, after) = (plain(started), plain(now))
        return keepingLaunchedHardware(before, now: after) != after
    }

    /// `machine` with each setting that says nothing left unsaid.
    private nonisolated static func plain(_ machine: Machine) -> Machine {
        var plain = machine
        for key: WritableKeyPath<Machine, Bool?> in [
            \.microphone, \.camera, \.vulkan, \.shareWritable, \.helper, \.printing, \.printingOpens, \.disposable,
            \.throwaway, \.returnMemory, \.captureMouse, \.touchpad, \.stealth, \.armProcessorID, \.offline,
            \.background, \.batterySaver, \.template,
        ] where plain[keyPath: key] == false {
            plain[keyPath: key] = nil
        }
        if plain.setupScreen == true { plain.setupScreen = nil }
        if plain.cores == .any { plain.cores = nil }
        if plain.custom == Machine.Hardware() { plain.custom = nil }
        var developer = plain.advanced
        developer.forward = ""
        if developer.debugLog == false { developer.debugLog = nil }
        if developer.sandbox == true { developer.sandbox = nil }
        if developer.clockFrozen == false { developer.clockFrozen = nil }
        if developer.blockTimeServers == true { developer.blockTimeServers = nil }
        plain.developer = developer == Machine.Developer() ? nil : developer
        return plain
    }

    func togglePause(_ id: UUID) {
        guard let status = statuses[id] else { return }
        Task { if await ask(status.paused ? "resume" : "pause", of: id) { refresh() } }
    }

    /// Machines being written out, which takes a while for one with much memory.
    private(set) var suspending: Set<UUID> = []
    /// The machine Suspend All is saving now, by name, which the foot of the window says.
    var suspendingAllAt: String?
    /// The round of Suspend All under way, which anyone else who asks for one waits for.
    @ObservationIgnored var suspendingAll: Task<SuspendRound, Never>?
    /// The saving of each machine in `suspending`, for whoever else asks for it.
    @ObservationIgnored private var writing: [UUID: Task<Bool, Never>] = [:]
    /// The process of each machine that was saved, until it is no longer counted as running.
    @ObservationIgnored private var saved: [UUID: Int32] = [:]

    /// Whether the machine as it is counted now has been saved, and so is only waiting to be missed.
    func wasSaved(_ id: UUID) -> Bool {
        running.contains(id) && saved[id] != nil && saved[id] == statuses[id]?.pid ?? 0
    }

    /// Save a running machine beside its disk and end it; the next start carries on from there. `saved` is told once
    /// that has worked.
    func suspend(_ id: UUID, saved: (@MainActor () -> Void)? = nil) {
        restarts[id] = nil
        guard !wasSaved(id), let write = beginWriting(id) else { return }
        Task { if await write.value { saved?() } }
    }

    /// The same, waited for. Says whether the machine was saved, also when it was already being saved.
    func suspendAndWait(_ id: UUID) async -> Bool {
        restarts[id] = nil
        if wasSaved(id) { return true }
        if let write = writing[id] ?? beginWriting(id) { return await write.value }
        return false
    }

    /// Note the machine as being saved, and save it. Nil when it is noted already.
    private func beginWriting(_ id: UUID) -> Task<Bool, Never>? {
        guard suspending.insert(id).inserted else { return nil }
        let write = Task {
            defer { writing[id] = nil }
            return await writeState(of: id)
        }
        writing[id] = write
        return write
    }

    /// Ask a machine noted in `suspending` to save itself.
    private func writeState(of id: UUID) async -> Bool {
        defer { suspending.remove(id) }
        // The last look at the screen, for the snapshots made while it sleeps.
        if let machine = machines.first(where: { $0.id == id }), machine.hasControls, !stillLife {
            let (disk, file) = (machine.disk, picture(of: id))
            _ = await control(disk, "screenshot 960 \(file.path)", 2000)
            pictures[id] = NSImage(contentsOf: file)
        }
        // The answer comes once the machine's memory has been written.
        guard await ask("suspend", of: id, within: 600_000) else { return false }
        saved[id] = statuses[id]?.pid ?? 0
        noteResumeWorked(id)
        keepLaunchedHardware(of: id)
        refresh()
        return true
    }

    private func launched(_ id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).launched.json")
    }

    /// When the run of a machine's process began; tests say.
    @ObservationIgnored var runStarted: (Int32) -> Date? = Control.runStarted

    /// A machine found running may have been started outside the app since its record was written, and the record of an
    /// earlier run must not be applied to this one. The app writes or touches the record just before it starts a
    /// machine, so a run that began at any other time is not the record's.
    private func dropStaleLaunchRecord(of id: UUID, pid: Int32) {
        guard let written = (try? FileManager.default.attributesOfItem(atPath: launched(id).path))?[.modificationDate]
                as? Date, let began = runStarted(pid) else { return }
        if !(-2...30).contains(began.timeIntervalSince(written)) {
            try? FileManager.default.removeItem(at: launched(id))
        }
    }

    /// What a machine was resumed with, where its record says other hardware or there is none. A resume that fails
    /// needs the record as it is; one that works shows that this is what the saved state fitted.
    @ObservationIgnored private var resumedWith: [UUID: Machine] = [:]

    /// Write down what a machine is about to be started with. One that resumes keeps the record of what it was first
    /// started with, which is marked as this run's, unless the hardware differs: then it may be an earlier run's.
    func noteLaunch(of machine: Machine) {
        let file = launched(machine.id)
        resumedWith[machine.id] = nil
        if !isSuspended(machine) {
            try? JSONEncoder().encode(machine).write(to: file)
        } else if let started = launchRecord(of: machine.id), !Self.hardwareDiffers(started, now: machine) {
            try? FileManager.default.setAttributes([.modificationDate: Date.now], ofItemAtPath: file.path)
        } else {
            resumedWith[machine.id] = machine
        }
    }

    /// The run that was resumed has been saved again, so what it was started with takes the record's place.
    private func noteResumeWorked(_ id: UUID) {
        guard let machine = resumedWith.removeValue(forKey: id) else { return }
        try? JSONEncoder().encode(machine).write(to: launched(id))
    }

    /// Keep the launch record in step with how a run ended. A run that suspended the machine leaves its settings as that
    /// run had them, and one that left no saved state leaves no record to be applied to a later one. A saved state from
    /// before this run is a resume that failed, which changes nothing by itself.
    private func settleLaunchRecord(of id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }), machine.disposable != true else { return }
        let state = Self.savedState(of: machine.disk)
        if let written = (try? FileManager.default.attributesOfItem(atPath: state))?[.modificationDate] as? Date {
            if let started = since[id], written >= started {
                noteResumeWorked(id)
                keepLaunchedHardware(of: id)
            }
        } else if FileManager.default.fileExists(atPath: machine.disk), !Self.inUse(machine.disk) {
            // Not while something holds the disk: a machine that is slow to answer is still running, and may yet be
            // suspended. Nor with the disk out of reach, where a saved state could not be seen.
            try? FileManager.default.removeItem(at: launched(id))
        }
    }

    /// The settings the machine was started with, where this app started it and they are kept.
    func launchRecord(of id: UUID) -> Machine? {
        (try? Data(contentsOf: launched(id))).flatMap { try? JSONDecoder().decode(Machine.self, from: $0) }
    }

    /// Put `picture` up as the last of the machine's screen.
    func keepPicture(_ picture: NSImage?, of id: UUID) { pictures[id] = picture }

    /// `machine` with the hardware of its launch record put back, when that is not what it has now.
    private func asLaunched(_ machine: Machine) -> Machine? {
        guard let started = launchRecord(of: machine.id) else { return nil }
        var kept = Self.keepingLaunchedHardware(started, now: machine)
        // The record may be of a run between the two whose changes were thrown away, which this one's are not to be.
        (kept.disposable, kept.throwaway, kept.template) = (machine.disposable, machine.throwaway, machine.template)
        return kept == machine ? nil : kept
    }

    /// Whether the run now under way was started with what the clipboard and file helper needs, which a change to the
    /// setting since does not alter. A machine started before this run of the app is asked about through its record.
    func servesHelper(_ id: UUID) -> Bool {
        if processes[id] != nil, let started = startedWithHelper[id] { return started }
        return launchRecord(of: id)?.helper == true
    }

    /// Put back the hardware a suspended machine was started with, and start it, so that it carries on.
    func resumeAsSuspended(_ id: UUID) {
        keepLaunchedHardware(of: id)
        guard let machine = machines.first(where: { $0.id == id }) else { return }
        _ = launch(self, machine)
    }

    /// Settings changed while the machine ran do not fit its saved state, which only the hardware it was started
    /// with can carry on from: put that hardware back.
    private func keepLaunchedHardware(of id: UUID) {
        guard let index = machines.firstIndex(where: { $0.id == id }),
              let kept = asLaunched(machines[index]) else { return }
        machines[index] = kept
        save()
    }

    /// `now` with the hardware it was started with (`started`) put back. What is not hardware stays as it is now: the
    /// choices that are not part of a saved state, and what the app noted or the person changed while it ran (its pin,
    /// tags, Mac rule and when it last started, which the launch record, written just before that, cannot know).
    nonisolated static func keepingLaunchedHardware(_ started: Machine, now: Machine) -> Machine {
        var kept = started
        kept.name = now.name
        kept.notes = now.notes
        kept.notifyWhenQuiet = now.notifyWhenQuiet
        kept.autoSuspend = now.autoSuspend
        kept.startWithApp = now.startWithApp
        kept.fullScreen = now.fullScreen
        kept.immersive = now.immersive
        kept.immersion = now.immersion
        kept.disk = now.disk
        // The list's, always: a record can be from before an earlier version dropped it and ran the machine without.
        (kept.diskBytes, kept.diskGrown, kept.diskGrownMost) = (now.diskBytes, now.diskGrown, now.diskGrownMost)
        kept.macSuspend = now.macSuspend
        kept.lastStarted = now.lastStarted
        kept.pinned = now.pinned
        kept.tags = now.tags
        kept.accent = now.accent
        kept.glyph = now.glyph
        kept.sshUser = now.sshUser
        // The forwarded ports are this Mac's side of the network, and no part of a saved state.
        if kept.advanced.forward != now.advanced.forward { kept.advanced.forward = now.advanced.forward }
        return kept
    }

    static func savedState(of disk: String) -> String { disk + ".suspend" }

    func isSuspended(_ machine: Machine) -> Bool {
        _ = stateRevision
        return !running.contains(machine.id) && machine.disposable != true
            && FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk))
    }

    /// Forget where a suspended machine was: its next start is a fresh one, as after cutting the power.
    func discardSavedState(of machine: Machine) {
        do {
            try FileManager.default.removeItem(atPath: Self.savedState(of: machine.disk))
        } catch {
            problem = String(localized: "Could not discard the saved state: \(error.localizedDescription)")
        }
        stateRevision += 1
    }

    /// The machine's window takes over its display and the keyboard; its own shortcut brings the Mac back.
    func enterImmersive(_ id: UUID) {
        showWindow(of: id)
        Task { _ = await ask("immersive on", of: id) }
    }

    func sendControlAltDelete(_ id: UUID) {
        Task {
            guard await ask("key ctrl+alt+delete", of: id) else { return }
            Notices.shared.post(String(localized: "Sent Control-Alt-Delete"), symbol: "keyboard")
        }
    }

    /// Text as `notvm ctl` writes what it types: one line, with breaks and tabs spelled out.
    nonisolated static func typed(_ text: String) -> String {
        text.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\n", with: "\\n")
            .replacingOccurrences(of: "\r", with: "\\n")
            .replacingOccurrences(of: "\t", with: "\\t")
    }

    /// Type what the Mac's clipboard holds into the machine.
    func typeClipboard(into id: UUID, from clipboard: NSPasteboard = .general) {
        guard let text = clipboard.string(forType: .string), !text.isEmpty else { return }
        let line = Self.typed(text)
        guard line.utf8.count < 60_000 else {
            problem = String(localized: "The clipboard holds too much to type.")
            return
        }
        // The machine answers once it has taken the text, which it then goes on typing.
        let said = text.count == 1 ? String(localized: "Typing 1 character into the machine")
            : String(localized: "Typing \(text.count) characters into the machine")
        Task {
            guard await ask("type \(line)", of: id) else { return }
            Notices.shared.post(said, symbol: "keyboard")
        }
    }

    /// Asks whether to import a machine whose file was opened; tests answer for themselves.
    @ObservationIgnored var confirmImport: @MainActor (String) -> Bool = { name in
        NSApp?.activate()
        return Library.importAlert(name).runModal() == .alertFirstButtonReturn
    }

    /// Asks whether a link may do what it says, once links are not allowed to; tests answer for themselves.
    @ObservationIgnored var confirmLink: @MainActor (MachineLink) -> Bool = { link in
        NSApp?.activate()
        let alert = NSAlert()
        alert.messageText = String(localized: "Allow this link to control a machine?")
        alert.informativeText = String(localized: """
            A web page or another app asked notvm to \(link.sentence). If you did not ask for that, choose Don’t Allow. \
            To stop being asked, turn on “Allow links to control machines” in Settings.
            """)
        alert.addButton(withTitle: String(localized: "Don’t Allow"))
        alert.addButton(withTitle: String(localized: "Allow"))
        return alert.runModal() == .alertSecondButtonReturn
    }

    /// Do what a `notvm://` address says, if the person allows it. Stopping is a polite shutdown, never a forced one,
    /// because any web page can open an address.
    @discardableResult
    func follow(_ link: MachineLink) -> Task<Void, Never> {
        Task {
            await firstLook?.value
            let allowed = UserDefaults.standard.bool(forKey: Settings.allowLinks)
            guard !link.needsConfirmation(linksAllowed: allowed) || confirmLink(link) else { return }
            act(on: link)
        }
    }

    private func act(on link: MachineLink) {
        guard let machine = machines.first(where: { $0.name.caseInsensitiveCompare(link.machine) == .orderedSame }) else {
            problem = String(localized: "No machine is called \"\(link.machine)\".")
            return
        }
        switch link.verb {
        case .start: if !running.contains(machine.id) { start(machine) }
        case .stop: if running.contains(machine.id) { shutDown(machine.id) }
        case .pause: if running.contains(machine.id), statuses[machine.id]?.paused != true { togglePause(machine.id) }
        case .resume: if running.contains(machine.id), statuses[machine.id]?.paused == true { togglePause(machine.id) }
        case .screenshot: if running.contains(machine.id), machine.hasControls { saveScreenshot(of: machine.id) }
        case .show: page = .machine(machine.id)
        }
    }

    /// Bring the machine's own window to the front.
    func showWindow(of id: UUID) {
        guard let pid = statuses[id]?.pid ?? processes[id]?.processIdentifier else { return }
        NSRunningApplication(processIdentifier: pid)?.activate()
    }

    private func keepAwake(_ wanted: Bool) {
        if wanted, awake == nil {
            awake = ProcessInfo.processInfo.beginActivity(
                options: .idleSystemSleepDisabled, reason: "A virtual machine is running")
        } else if !wanted, let activity = awake {
            ProcessInfo.processInfo.endActivity(activity)
            awake = nil
        }
    }

    /// Keep the machine's last picture of its screen with the snapshot just made of its disk. The machine is off by
    /// then, so this is how its screen looked when it last ran (or was suspended); nothing is asked of the guest.
    func keepPicture(for machine: Machine, with name: String) {
        guard !stillLife else { return }
        SnapshotPictures.keep(picture(of: machine.id), disk: machine.disk, name: name)
    }

    /// A snapshot named for the time. Says whether it was taken.
    @discardableResult
    func takeSnapshot(of machine: Machine) async -> Bool {
        await snapshot("save", AutoSnapshots.formatter().string(from: .now), of: machine)
    }

    func capture(of id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).pcap")
    }

    /// The program and firmware inside the app, or those of a checkout when there are none (`swift run`), or when
    /// `NOTVM_ROOT` asks for them.
    var binary: URL {
        binaryOverride ?? bundled("Contents/Helpers/notvm") ?? root.appendingPathComponent("target/release/notvm")
    }
    /// Tests give a program of their own, which stands in for `notvm`.
    @ObservationIgnored var binaryOverride: URL?
    /// Whether the programs come from a checkout being worked on, whose owner can build them, rather than from inside a
    /// copy of the app that was given out.
    var fromCheckout: Bool {
        ProcessInfo.processInfo.environment["NOTVM_ROOT"] != nil
            || Bundle.main.object(forInfoDictionaryKey: "NotvmRoot") != nil || Bundle.main.bundleURL.pathExtension != "app"
    }
    /// The program that runs macOS machines.
    var macBinary: URL { bundled("Contents/Helpers/notvm-mac") ?? root.appendingPathComponent("target/release/notvm-mac") }
    private func program(for machine: Machine) -> URL { machine.system == .macos ? macBinary : binary }
    private var firmware: URL {
        bundled("Contents/Resources/notvm-efi.fd") ?? root.appendingPathComponent("artifacts/notvm-efi.fd")
    }

    private func bundled(_ path: String) -> URL? {
        guard ProcessInfo.processInfo.environment["NOTVM_ROOT"] == nil else { return nil }
        let file = Bundle.main.bundleURL.appendingPathComponent(path)
        return FileManager.default.fileExists(atPath: file.path) ? file : nil
    }

    /// What Start runs, for pasting into a terminal.
    private func identityFile(of id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).profile")
    }

    /// Put the machine's hardware names, if it has any of its own, where `arguments` points.
    private func writeIdentity(of machine: Machine) throws {
        guard let text = machine.hardwareProfile else { return }
        try text.write(to: identityFile(of: machine.id), atomically: true, encoding: .utf8)
    }

    private func arguments(_ machine: Machine) -> [String] {
        let named = machine.hardwareProfile != nil
        return machine.arguments(
            firmware: firmware.path, capture: capture(of: machine.id).path,
            identity: named ? identityFile(of: machine.id).path : nil, window: Immersion.options(for: machine) + density,
            verbose: UserDefaults.standard.bool(forKey: Settings.debugLog))
    }

    /// The density the machine's screen says it has: twice the usual on a Retina display, so that the system in it
    /// draws things at a size that can be read, as the Mac does.
    private var density: [String] {
        let scale = NSScreen.main?.backingScaleFactor ?? 1
        return scale > 1 ? ["--dpi", String(Int(110 * scale))] : []
    }

    /// Put the command on the clipboard, with what it needs to work when pasted into a terminal.
    func copyCommandLine(_ machine: Machine, to pasteboard: NSPasteboard = .general) {
        let machine = forgettingOutgrownSize(machine)
        do {
            try writeIdentity(of: machine)
        } catch {
            problem = String(localized: "Cannot write the machine’s hardware names: \(error.localizedDescription)")
            return
        }
        pasteboard.clearContents()
        pasteboard.setString(commandLine(machine), forType: .string)
        Notices.shared.post(String(localized: "Command copied"), symbol: "doc.on.doc")
    }

    private static func environment(for machine: Machine) -> [String: String] {
        guard machine.system != .windows && machine.graphics && machine.acceleration else { return [:] }
        return machine.vulkan == true ? ["NOTVM_3D": "1", "NOTVM_VULKAN": "1"] : ["NOTVM_3D": "1"]
    }

    func commandLine(_ machine: Machine) -> String {
        let set = Self.environment(for: machine).sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value) " }.joined()
        let words = [program(for: machine).path] + arguments(machine)
        return set + words.map { word in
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

    /// Why the log of a machine could not be made: mostly that there is no room for it.
    func cannotLog(_ id: UUID, writing: (URL) throws -> Void = { try Data([0]).write(to: $0) }) -> String {
        let trial = machineLogs.appendingPathComponent(".\(UUID().uuidString).log")
        defer { try? FileManager.default.removeItem(at: trial) }
        do {
            try writing(trial)
        } catch where Self.saysFull(error) {
            return String(localized: "There is no room left for its log. Free up some space, then try again.")
        } catch {}
        return String(localized: "Cannot write \(log(of: id).path).")
    }

    /// Start a machine, or say why not as the problem. False if it was not started, which with no new problem is
    /// because it is started already or its disk is being worked on.
    @discardableResult
    func start(_ machine: Machine) -> Bool {
        guard processes[machine.id] == nil, !busy.contains(machine.id) else { return false }
        let cannot = String(localized: "Cannot start “\(machine.name)”")
        guard machine.template != true else {
            alert(cannot, String(localized: "It is a template. Make a new machine from it, or turn off “Use as a template” to change it."))
            return false
        }
        guard FileManager.default.fileExists(atPath: machine.disk) else {
            let disk = (machine.disk as NSString).abbreviatingWithTildeInPath
            alert(cannot, String(localized: "Its disk file is missing: \(disk). Move the file back, or remove this machine."))
            return false
        }
        guard !Self.inUse(machine.disk) else {
            alert(cannot, String(localized: "It is already running."))
            return false
        }
        for needed in (machine.system == .macos ? [macBinary] : [binary, firmware]) where !FileManager.default.fileExists(atPath: needed.path) {
            alert(cannot, fromCheckout ? String(localized: "\(needed.path) is missing. Build notvm first (see the README).")
                  : String(localized: "Part of notvm is missing. Download notvm again."))
            return false
        }
        let machine = forgettingOutgrownSize(machine)
        // A file, not a pipe: the machine keeps running, and printing, if the app is closed.
        guard let output = openLog(of: machine.id) else {
            alert(cannot, cannotLog(machine.id))
            return false
        }
        let process = Process()
        let input = Self.machineInput()
        process.executableURL = program(for: machine)
        // Where relative paths among a machine's options are looked for.
        process.currentDirectoryURL = store.deletingLastPathComponent()
        do {
            try writeIdentity(of: machine)
        } catch {
            alert(cannot, String(localized: "Cannot write the machine’s hardware names: \(error.localizedDescription)"))
            return false
        }
        process.arguments = arguments(machine)
        forwarded[machine.id] = Set(machine.advanced.ports)
        process.environment = ProcessInfo.processInfo.environment.merging(Self.environment(for: machine)) { $1 }
        process.standardInput = input
        process.standardOutput = output
        process.standardError = output
        let id = machine.id
        process.terminationHandler = { [weak self] ended in
            let status = ended.terminationStatus
            Task { @MainActor in self?.ended(id, status: status) }
        }
        noteLaunch(of: machine)
        forced.remove(machine.id)
        saved[machine.id] = nil
        startedWithHelper[machine.id] = machine.helper == true && machine.hasNetwork
        do {
            try process.run()
        } catch {
            alert(cannot, error.localizedDescription)
            return false
        }
        Self.log.info("started a machine, process \(process.processIdentifier)")
        processes[id] = process
        inputs[id] = input
        running.insert(id)
        since[id] = .now
        markStarted(id)
        return true
    }

    /// The process of a machine started here has ended: it is off.
    func ended(_ id: UUID, status: Int32) {
        // The last of what it printed, while it still counts as running.
        readConsoles()
        let why = Self.reason(in: consoles[id] ?? "")
        Self.log.info("a machine ended with status \(status)")
        processes[id] = nil
        inputs[id] = nil
        refresh()
        stateRevision += 1
        let cut = forced.remove(id) != nil
        let machine = machines.first { $0.id == id }
        let thrownAway = machine.map(isUntouchedTrial) ?? false
        let failed = !cut && status != 0
        // One that stopped with an error did not shut down, and is not started again.
        let restarting = failed ? restarts.removeValue(forKey: id) : nil
        if let machine { noteInstall(machine, status: status, cut: cut) }
        // Before a throwaway machine goes, and its console and log with it.
        let report = failed ? Self.crashReport(in: consoles[id] ?? "", folder: crashFolder) : nil
        let kept = failed && thrownAway ? machine.flatMap { keepForReport($0) } : nil
        if let machine, machine.isThrowaway { discard(machine) }
        if !thrownAway { settleLaunchRecord(of: id) }
        // Only a resume that failed leaves a saved state that other settings would fit.
        var resume = false
        if failed, !thrownAway, let machine, machine.disposable != true,
           FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk)) {
            resume = asLaunched(machine) != nil
        }
        guard failed else { return }
        let words = Self.stopped(machine?.name ?? String(localized: "The machine"), why: why, report: report != nil,
                                 thrownAway: thrownAway)
        let said = restarting.map {
            words.message + " " + ($0.snapshot ? String(localized: "No snapshot was taken and it was not started again.")
                : String(localized: "It was not started again."))
        }
        alert(words.title, said ?? words.message)
        (crashReport, problemMachine, problemKept) = (report, id, kept)
        if resume { problemResume = id }
    }

    /// What is said of a machine that stopped with an error, from the reason it gave and whether it left a report.
    nonisolated static func stopped(_ name: String, why: String?, report: Bool, thrownAway: Bool)
        -> (title: String, message: String) {
        let title = report ? String(localized: "“\(name)” stopped unexpectedly")
            : String(localized: "“\(name)” stopped with an error")
        let message = if report {
            thrownAway ? String(localized: "It was thrown away. The crash report says why it stopped.")
                : String(localized: "Start it again. If it keeps happening, the crash report says why.")
        } else if thrownAway {
            why.map { String(localized: "It was thrown away. \($0)") } ?? String(localized: "It was thrown away.")
        } else {
            why ?? String(localized: "The Console tab on its page says why.")
        }
        return (title, message)
    }

    /// A program's complaint as a sentence of the app's: without the tag it is printed with, with a capital and a full
    /// stop.
    nonisolated static func sentence(_ complaint: String) -> String {
        var words = complaint.trimmingCharacters(in: .whitespacesAndNewlines)
        if words.hasPrefix("notvm: ") { words.removeFirst("notvm: ".count) }
        guard let first = words.first, let last = words.last else { return words }
        return first.uppercased() + words.dropFirst() + (".!?…".contains(last) ? "" : ".")
    }

    /// Where notvm writes what it knows of a crash.
    nonisolated static let crashReports = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Library/Logs/notvm")

    /// The crash report a machine's own notvm wrote, from the line it printed on its console: reports are named
    /// after the disk, which another machine's can share. Only a file among the reports that is there counts, as the
    /// system in the machine prints on the same console.
    nonisolated static func crashReport(in console: String, folder: URL = crashReports) -> URL? {
        let notice = "[notvm] a crash report is in "
        guard let line = console.split(whereSeparator: \.isNewline).last(where: { $0.hasPrefix(notice) }) else {
            return nil
        }
        let report = URL(fileURLWithPath: String(line.dropFirst(notice.count))).standardizedFileURL
        guard report.deletingLastPathComponent().path == folder.standardizedFileURL.path,
              report.pathExtension == "txt",
              FileManager.default.fileExists(atPath: report.path) else { return nil }
        return report
    }

    /// What notvm last said of its own trouble, in the app's words where it names an option.
    static func reason(in console: String) -> String? {
        guard let line = console.split(whereSeparator: \.isNewline).last(where: { $0.hasPrefix("notvm: ") }) else {
            return nil
        }
        return sentence(line.dropFirst("notvm: ".count)
            .replacingOccurrences(of: "--discard-state starts the machine afresh",
                                  with: String(localized: "To start afresh, use Discard Saved State on the machine’s page")))
    }

    /// Press the power button: the system in the machine shuts itself down. Asked for by the person, so it stays off.
    func shutDown(_ id: UUID) {
        restarts[id] = nil
        powerButton(self, id)
    }

    /// What presses it; tests catch it.
    @ObservationIgnored var powerButton: @MainActor (Library, UUID) -> Void = {
        $0.request("shutdown", else: "\u{1}p", of: $1)
    }

    /// Cut the power, as holding the button of a real computer would.
    func forceStop(_ id: UUID) {
        forced.insert(id)
        restarts[id] = nil
        request("stop", else: "\u{1}x", of: id)
    }

    /// Whether the serial console can be typed into: only that of a machine this run of the app started.
    func hasConsole(_ id: UUID) -> Bool { inputs[id] != nil }

    /// Ask over the control socket; a disposable machine beside another on the same disk has none, and is asked
    /// through its console. The question goes away from the main thread, and a machine that does not answer is said so.
    func request(_ request: String, else keys: String, of id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }) else { return }
        if processes[id] != nil && machine.disposable == true {
            send(keys, to: id)
            return
        }
        let disk = machine.disk
        Task {
            let answer = await Task.detached { Control.ask(disk, request, within: 2000) }.value
            guard answer == nil, running.contains(id) else { return }
            // A pid the socket gave is checked again now, as it may have been given to another program since.
            let reported = statuses[id].map(\.pid).flatMap { Control.isMachine($0) ? $0 : nil }
            if request == "stop", let pid = processes[id]?.processIdentifier ?? reported {
                // Cutting the power has to work on a machine that has hung.
                kill(pid, SIGKILL)
            } else if inputs[id] != nil {
                send(keys, to: id)
            } else {
                restarts[id] = nil
                notResponding(machine.name)
            }
        }
    }

    /// The pipe a machine started here is typed into through. A machine that has died no longer reads it, and writing
    /// to it then must be an error that is passed over, not a signal that ends the app.
    nonisolated static func machineInput() -> Pipe {
        let pipe = Pipe()
        _ = fcntl(pipe.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1)
        return pipe
    }

    private func send(_ keys: String, to id: UUID) {
        try? inputs[id]?.fileHandleForWriting.write(contentsOf: Data(keys.utf8))
    }

    private var polling = false
    private var missed: [UUID: Int] = [:]
    /// Whether a pid is a machine's process at this moment; tests say.
    @ObservationIgnored var isMachine: @MainActor (Int32) -> Bool = { Control.isMachine($0) }

    /// Whether a notification is wanted now: the person asked to be told, and is not looking at the app.
    private var tells: Bool {
        !appIsInFront() && UserDefaults.standard.object(forKey: Settings.notify) as? Bool ?? true
    }

    /// Tell the user a download has ended, under the same setting as a stopped machine.
    func announceDownload(title: String, body: String, id: String) {
        if tells { notify(title, body, id) }
    }

    /// Tell the user a machine has stopped, if they asked to be told and are not looking at the app.
    private func announceStop(_ id: UUID) {
        guard tells, let machine = machines.first(where: { $0.id == id }) else { return }
        // A machine that left a saved state was suspended, not stopped. Who suspended it on its own says so.
        if machine.disposable != true, FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk)) { return }
        notify(machine.name, String(localized: "The machine has stopped."), id.uuidString)
    }

    /// Posts a notification; tests catch it.
    @ObservationIgnored var notify: @MainActor (_ title: String, _ body: String, _ id: String) -> Void = {
        guard Bundle.main.bundleIdentifier != nil else { return }
        post(title: $0, body: $1, id: $2)
    }
    /// Whether the person is looking at the app, and so needs no notification; tests say.
    @ObservationIgnored var appIsInFront: @MainActor () -> Bool = { NSApp?.isActive ?? true }

    nonisolated static func post(title: String, body: String, id: String) {
        let center = UNUserNotificationCenter.current()
        center.requestAuthorization(options: [.alert, .sound]) { granted, _ in
            guard granted else { return }
            let content = NotificationRoute.content(title: title, body: body, id: id)
            center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
        }
    }

    /// Say that the app suspended a machine by itself, and why. Only once it has.
    func announceSuspend(of machine: Machine, why: String) {
        notify(machine.name, String(localized: "Suspended. \(why)"), machine.id.uuidString + ".suspend")
    }

    /// What each running machine's load looks like, for those that are to be told of or suspended.
    @ObservationIgnored private var quiet: [UUID: Quiet] = [:]
    /// Says that a machine has gone quiet; tests catch it.
    @ObservationIgnored var announceQuiet: @MainActor (Machine) -> Void = { machine in
        guard Bundle.main.bundleIdentifier != nil, !(NSApp?.isActive ?? true) else { return }
        post(title: machine.name, body: String(localized: "The machine has gone quiet. Its work may be finished."),
             id: machine.id.uuidString + ".quiet")
    }

    /// Whether a window of the machine of process `pid` is on the screen; tests say.
    @ObservationIgnored var windowVisible: (Int32) -> Bool = { WindowSight.isOnScreen(pid: $0) }
    /// Suspends a machine that was set to be, and says so; tests catch it.
    @ObservationIgnored var autoSuspended: @MainActor (Library, Machine, Machine.AutoSuspend) -> Void = { library, machine, rule in
        let why = rule.when == .idle ? String(localized: "It was idle for \(rule.minutes) minutes.")
            : String(localized: "Its window was out of sight for \(rule.minutes) minutes.")
        library.suspend(machine.id) { [weak library] in library?.announceSuspend(of: machine, why: why) }
    }
    @ObservationIgnored private var suspendTried: [UUID: Date] = [:]
    /// When each machine was last suspended for the Mac's sake, which a failed one is not tried again straight away.
    @ObservationIgnored var macSuspendTried: [UUID: Date] = [:]
    /// How long after an automatic suspend that did not work the next is tried.
    nonisolated static let suspendRetry: TimeInterval = 300

    /// Look at the processor time and window of each running machine that is to be told of when it goes quiet or
    /// suspended when it is idle or unseen. Told of: busy for a minute or more, then idle for as many minutes as it was
    /// set to, said once until it is busy again.
    func watchQuiet(now: Date = .now) {
        for id in running {
            guard let machine = machines.first(where: { $0.id == id }),
                  machine.notifyWhenQuiet != nil || machine.autoSuspend != nil,
                  statuses[id]?.paused != true, let usage = usage[id] else {
                quiet[id] = nil
                continue
            }
            var watch = quiet[id] ?? Quiet()
            watch.add(load: usage.cores / Double(max(1, machine.cpus)), now: now)
            let rule = machine.hasControls ? machine.autoSuspend : nil
            if rule?.when == .unseen, let pid = statuses[id]?.pid ?? processes[id]?.processIdentifier {
                // The small window is a way of seeing it too.
                watch.add(windowVisible: windowVisible(pid) || floating == id, now: now)
            }
            if let minutes = machine.notifyWhenQuiet, watch.finishedWork(after: minutes, now: now) {
                announceQuiet(machine)
                watch.rearm()
            }
            quiet[id] = watch
            if let rule, !suspending.contains(id), !stillLifeOrBusy(id), restarts[id] == nil,
               rule.when == .idle ? watch.idle(for: rule.minutes, now: now) : watch.unseen(for: rule.minutes, now: now),
               suspendTried[id].map({ now.timeIntervalSince($0) >= Self.suspendRetry }) ?? true {
                suspendTried[id] = now
                autoSuspended(self, machine, rule)
            }
        }
        for id in quiet.keys where !running.contains(id) { quiet[id] = nil; suspendTried[id] = nil }
    }

    /// Whether something is being done to the machine's disk, which is not the time to suspend it.
    private func stillLifeOrBusy(_ id: UUID) -> Bool { busy.contains(id) }

    /// Make a raw disk bigger. The system inside must then be told to use the room. Where that takes a while, the
    /// task that is at it.
    @discardableResult
    func grow(_ machine: Machine, toGigabytes size: Int) -> Task<Void, Never>? {
        guard !running.contains(machine.id), !busy.contains(machine.id) else { return nil }
        if URL(fileURLWithPath: machine.disk).pathExtension == "ndisk" {
            // notvm's own format has a table to grow with it. The command line counts in billions of bytes.
            let gigabytes = ((UInt64(size) << 30) + 999_999_999) / 1_000_000_000
            activity[machine.id] = String(localized: "Growing disk…")
            return Task {
                _ = await tool(["img", "grow", machine.disk, String(gigabytes)])
                activity[machine.id] = nil
            }
        }
        let disk = URL(fileURLWithPath: machine.disk)
        do {
            let file = try FileHandle(forWritingTo: disk)
            defer { try? file.close() }
            let held = try file.seekToEnd()
            guard UInt64(size) << 30 > held else {
                problem = String(localized: "A disk can only be made bigger.")
                return nil
            }
            let volume = self.volume(of: disk.deletingLastPathComponent())
            if let why = volume.refusal(size, needing: Int64(clamping: (UInt64(size) << 30) - held)) {
                problem = why
                return nil
            }
            let before = machines.first { $0.id == machine.id }?.diskGrown
            if volume.sparse {
                try file.truncate(atOffset: UInt64(size) << 30)
                noteGrown(machine.id, to: UInt64(size) << 30)
                return nil
            }
            // Noted first, so that a disk left long by a quit in the middle is still known for one made here.
            noteGrown(machine.id, to: UInt64(size) << 30)
            activity[machine.id] = String(localized: "Growing disk…")
            coming[disk.path] = UInt64(size) << 30
            return Task {
                let failed = await lengthening(disk, to: UInt64(size) << 30, on: volume)
                (activity[machine.id], coming[disk.path]) = (nil, nil)
                if let failed {
                    try? FileHandle(forWritingTo: disk).truncate(atOffset: held)
                    noteGrown(machine.id, to: before)
                    problem = String(localized: "Could not grow the disk: \(failed)")
                }
                // The page measures the disk again.
                stateRevision += 1
            }
        } catch {
            problem = String(localized: "Could not grow the disk: \(error.localizedDescription)")
            return nil
        }
    }

    private func noteGrown(_ id: UUID, to bytes: UInt64?) {
        if var grown = machines.first(where: { $0.id == id }), grown.diskBytes != nil {
            grown.diskGrown = bytes
            update(grown)
        }
        // The page measures the disk again.
        stateRevision += 1
    }

    /// Make a raw disk bigger, after a snapshot of it as it is, if the person has not turned that off.
    func growSafely(_ machine: Machine, toGigabytes size: Int) async {
        guard !running.contains(machine.id), activity[machine.id] == nil else { return }
        if AutoSnapshots.beforeRisk, machine.hasControls {
            // Said before the snapshot, which where it is a whole second copy could use up the room the grow needs.
            if let why = whyNotGrownAfterSnapshot(machine, toGigabytes: size) {
                problem = why
                return
            }
            activity[machine.id] = String(localized: "Taking a snapshot first…")
            let taken = await autoSnapshot(machine, .grow)
            activity[machine.id] = nil
            guard taken else { return }
        }
        await grow(machine, toGigabytes: size)?.value
    }

    /// Why there is no room for a snapshot of a raw disk and the grow after it, or nil where there is.
    private func whyNotGrownAfterSnapshot(_ machine: Machine, toGigabytes size: Int) -> String? {
        let disk = URL(fileURLWithPath: machine.disk)
        var found = stat()
        guard disk.pathExtension != "ndisk", stat(machine.disk, &found) == 0 else { return nil }
        let (held, asked) = (Int64(found.st_size), Int64(clamping: size) << 30)
        guard asked > held else { return nil }
        let volume = self.volume(of: disk.deletingLastPathComponent())
        if let why = volume.refusal(size, needing: asked - held) { return why }
        guard !volume.sparse, let free = volume.free, asked > free else { return nil }
        let has = max(0, free >> 30)
        return String(localized: """
            A \(size) GB disk does not fit on “\(volume.name)”, which has \(has) GB free, after the snapshot that is taken \
            first, which there needs as much room as the disk has now. Turn that off in Settings, or free up room.
            """)
    }

    /// Delete the snapshots the app took by itself, which gives their room back. Not while the machine runs or is being
    /// worked on, and never those a person made.
    func deleteAutomaticSnapshots(of machine: Machine) async {
        guard !running.contains(machine.id), activity[machine.id] == nil else { return }
        activity[machine.id] = String(localized: "Deleting snapshots…")
        defer { activity[machine.id] = nil }
        await loadSnapshots(machine)
        for name in (snapshots[machine.id] ?? []) where AutoSnapshots.parse(name) != nil {
            guard await snapshotTool([machine.disk, "delete", name]) != nil else { break }
        }
        await loadSnapshots(machine)
    }

    private func refresh() {
        Task { await poll() }
        if schedulesItself, Date.now.timeIntervalSince(lastScheduleLook) >= SnapshotSchedule.lookEvery,
           SnapshotSchedule.interval != .never {
            Task { await takeScheduledSnapshots() }
        }
    }

    /// Why each machine's last scheduled snapshot failed, until a snapshot of it works or the person dismisses it.
    var scheduledFailures: [UUID: String] = [:]
    /// When the app last looked at which machines are due a snapshot, and when it last tried for each.
    @ObservationIgnored private var lastScheduleLook = Date.distantPast
    /// Whether the app looks for itself, every few minutes; tests call `takeScheduledSnapshots` at times of their own.
    @ObservationIgnored var schedulesItself = true
    @ObservationIgnored private var scheduleTried: [UUID: Date] = [:]

    /// Take the snapshot each machine that is off is due, if the person asked for them. A try that fails is not shown
    /// as a problem, as nobody asked at that moment: the machine's page says so, and it is made again an hour on.
    func takeScheduledSnapshots(now: Date = .now) async {
        lastScheduleLook = now
        let interval = SnapshotSchedule.interval
        guard interval != .never, !stillLife else { return }
        await firstLook?.value
        for machine in machines {
            guard SnapshotSchedule.eligible(machine, running: running.contains(machine.id), busy: busy.contains(machine.id)),
                  restarts[machine.id] == nil,
                  FileManager.default.fileExists(atPath: machine.disk),
                  scheduleTried[machine.id].map({ now.timeIntervalSince($0) >= SnapshotSchedule.retryAfter }) ?? true
            else { continue }
            // Nobody asked at this moment, so what goes wrong is kept for the machine's page rather than put up.
            func note(_ why: String) { scheduledFailures[machine.id] = why }
            await loadSnapshots(machine, quietly: note)
            // Not known, so not done: the list could not be read.
            guard let names = snapshots[machine.id],
                  SnapshotSchedule.isDue(last: SnapshotSchedule.last(in: names), now: now, interval: interval) else { continue }
            scheduleTried[machine.id] = now
            // Rechecked: a machine may have been started while the list was read.
            guard !running.contains(machine.id), activity[machine.id] == nil else { continue }
            activity[machine.id] = String(localized: "Taking a snapshot…")
            if await autoSnapshot(machine, .scheduled, now: now, quietly: note) { scheduleTried[machine.id] = nil }
            activity[machine.id] = nil
        }
    }

    /// Ask every machine whether it is running, away from the main thread: one that has hung must not freeze the app.
    private func poll() async {
        guard !polling, !stillLife else { return }
        polling = true
        defer { polling = false }
        let asked = machines.map { ($0.id, $0.disk) }
        let found = await Task.detached {
            var answers: [UUID: Control.Status] = [:]
            for (id, disk) in asked { answers[id] = Control.status(disk, within: 1000) }
            return answers
        }.value
        apply(found)
    }

    /// Take in who answered. Tests call it with answers of their own.
    func apply(_ asked: [UUID: Control.Status]) {
        // Machines started here are known from their processes; the others answer on their sockets. One that is slow
        // to answer is not taken for a stopped one.
        var answers = asked
        for machine in machines where answers[machine.id] == nil {
            if processes[machine.id]?.isRunning == true {
                answers[machine.id] = statuses[machine.id]
            } else if running.contains(machine.id) {
                // A machine seen running has to miss two answers in a row before it counts as stopped, and never does
                // while the process that last answered is there: on a busy Mac an answer can take seconds.
                missed[machine.id, default: 0] += 1
                let alive = statuses[machine.id].map { isMachine($0.pid) } ?? false
                if missed[machine.id]! < 2 || alive { answers[machine.id] = statuses[machine.id] }
            }
        }
        for (id, _) in asked { missed[id] = nil }
        sweepThrowaways(alive: Set(answers.keys))
        // Two machines on one disk (disposable ones) would both be given the answer of the first.
        let found = Set(machines.filter { processes[$0.id] != nil || answers[$0.id] != nil }.map(\.id))
        if statuses != answers { statuses = answers }
        Recordings.shared.match(answers)
        if running != found {
            for id in found.subtracting(running) {
                since[id] = .now
                if let pid = answers[id]?.pid { dropStaleLaunchRecord(of: id, pid: pid) }
                noteOpenPorts(of: id)
            }
            for id in running.subtracting(found) {
                settleLaunchRecord(of: id)
                sticksMayBeIn.remove(id)
                dismissStickNotices(of: id)
                saved[id] = nil
                // What this run had open says nothing of the next, which may be started outside the app.
                forwarded[id] = nil
                since[id] = nil
                usage[id] = nil
                history[id] = nil
                // One that is about to be started again has not stopped, as far as anyone need be told.
                if restarts[id] == nil { announceStop(id) }
            }
            running = found
            Recordings.shared.end(except: found)
            NSApp?.dockTile.badgeLabel = running.isEmpty ? nil : String(running.count)
        }
        // With the schedule turned off there is nothing left to be failing.
        if !scheduledFailures.isEmpty, SnapshotSchedule.interval == .never { scheduledFailures = [:] }
        advanceRestarts()
        easeMachines()
        for id in running {
            // Only the machine's own process: the one this app started may be a supervisor around it.
            guard let pid = answers[id]?.pid else { continue }
            usage[id] = meter.read(pid)
            if let now = usage[id] {
                history[id] = Array(((history[id] ?? []) + [now]).suffix(Self.historyLength))
            }
        }
        refreshDockPicture()
        watchQuiet()
        keepAwake(!running.isEmpty && UserDefaults.standard.bool(forKey: Settings.keepAwake))
        ticks += 1
        // No pictures of screens nobody can see: the app's windows may all be covered, by a machine's own for one.
        // The pages that show them are in the main window; the small window being seen says nothing of it.
        if watchers > 0 && ticks % 2 == 0 && mainWindowShown() { takePictures() }
        readConsoles()
    }

    /// Which log was read, and how far it had come.
    struct ConsoleLook: Equatable {
        let file: UInt64
        let size: Int64
        let seconds, nanoseconds: Int
    }

    /// What each running machine has printed on its serial console.
    private func readConsoles() {
        for id in running { readConsole(id) }
    }

    /// The same for one that is not running, from the log of its last run.
    func loadConsole(_ id: UUID) {
        if !running.contains(id) { readConsole(id) }
    }

    private func readConsole(_ id: UUID) {
        // A machine's process may write where its log is: a link in its place is not followed, nor a pipe waited for.
        let log = open(log(of: id).path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard log >= 0 else { return }
        let file = FileHandle(fileDescriptor: log, closeOnDealloc: true)
        defer { try? file.close() }
        // Most machines print nothing for hours, and the codes are slow to take out.
        var now = stat()
        guard fstat(log, &now) == 0, now.st_mode & S_IFMT == S_IFREG else { return }
        let look = ConsoleLook(file: now.st_ino, size: now.st_size, seconds: now.st_mtimespec.tv_sec,
                               nanoseconds: now.st_mtimespec.tv_nsec)
        if consoles[id] != nil, consoleLooks[id] == look { return }
        consoleLooks[id] = look
        consoleReads += 1
        let size = (try? file.seekToEnd()) ?? 0
        try? file.seek(toOffset: size > 20_000 ? size - 20_000 : 0)
        let text = String(decoding: (try? file.readToEnd()) ?? Data(), as: UTF8.self)
        let plain = text.replacingOccurrences(
            of: "\u{1B}\\[[0-9;?=]*[A-Za-z]", with: "", options: .regularExpression
        ).replacingOccurrences(of: "\r", with: "")
        if consoles[id] != plain { consoles[id] = plain }
    }
}

// MARK: - Pictures of the app

extension Library {
    /// What a made-up machine is doing, for a picture of the app.
    struct Pose {
        var running = false
        var paused = false
        /// The process it is said to run in; none that exists, unless a test needs one.
        var pid: Int32 = 0
        /// The last minute of use, oldest first.
        var usage: [Usage] = []
        var since: Date?
        var picture: NSImage?
        var console: String?
        var snapshots: [String]?
        /// What is being done to its disk, as `activity` says it.
        var activity: String?
        var suspending = false
    }

    /// Show work under way that no machine's page shows. Only for a library whose `stillLife` is set.
    func pose(working messages: [String]) {
        precondition(stillLife, "a library that watches real machines is not posed")
        working = messages
    }

    /// Show `id` as doing what `pose` says. Only for a library whose `stillLife` is set, which nothing then undoes.
    func pose(_ id: UUID, _ pose: Pose) {
        precondition(stillLife, "a library that watches real machines is not posed")
        if pose.running {
            running.insert(id)
            statuses[id] = Control.Status("\(pose.paused ? "paused" : "running") \(pose.pid) -")
            usage[id] = pose.usage.last
            history[id] = pose.usage
            since[id] = pose.since
        }
        pictures[id] = pose.picture
        consoles[id] = pose.console
        snapshots[id] = pose.snapshots
        activity[id] = pose.activity
        if pose.suspending { suspending.insert(id) }
    }
}
