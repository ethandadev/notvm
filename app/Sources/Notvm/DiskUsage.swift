import SwiftUI

/// What a machine's disks and snapshots take of the Mac's room, against the size the machine sees.
struct DiskUsage: Equatable {
    struct Part: Equatable, Identifiable {
        let id: String
        let title: String
        /// The size the machine sees.
        let virtual: Int64
        /// What the file takes on this Mac. Less, for a disk that has not been filled.
        let actual: Int64
    }

    var parts: [Part]
    /// What the snapshots take, in all, and how many of the app's own are among them.
    var snapshotBytes: Int64
    var snapshotCount: Int
    var automatic: [String]

    var virtualTotal: Int64 { parts.reduce(0) { $0 + $1.virtual } }
    var actualTotal: Int64 { parts.reduce(snapshotBytes) { $0 + $1.actual } }

    /// Read the sizes of the files. `snapshotSizes` is what each snapshot takes, as the library has found it.
    static func measure(
        disk: String, secondDisk: String?, snapshots: [String], snapshotSizes: [String: Int64]
    ) -> DiskUsage {
        var parts: [Part] = []
        if let space = DiskSpace(disk) {
            parts.append(Part(id: "disk", title: String(localized: "Disk"), virtual: space.size, actual: space.used))
        }
        if let secondDisk, let space = DiskSpace(secondDisk) {
            parts.append(Part(id: "second", title: String(localized: "Second disk"), virtual: space.size, actual: space.used))
        }
        return DiskUsage(
            parts: parts, snapshotBytes: snapshots.reduce(0) { $0 + (snapshotSizes[$1] ?? 0) },
            snapshotCount: snapshots.count, automatic: AutoSnapshots.own(snapshots, disk: disk))
    }
}

/// The page's section on room: how much each disk has been given and how much of that it takes, and the snapshots.
struct DiskUsageSection: View {
    @Environment(Library.self) private var library
    let machine: Machine
    @State private var deleting = false

    private var locked: Bool { library.running.contains(machine.id) || library.busy.contains(machine.id) }

    var body: some View {
        let usage = DiskUsage.measure(
            disk: machine.disk, secondDisk: machine.secondDisk, snapshots: library.snapshots[machine.id] ?? [],
            snapshotSizes: library.snapshotSizes[machine.id] ?? [:])
        // One disk alone is what the "Space" row above says already.
        if usage.parts.count > 1 || usage.snapshotCount > 0 { section(usage) }
    }

    private func section(_ usage: DiskUsage) -> some View {
        Section("Disk usage") {
            ForEach(usage.parts) { part in
                LabeledContent(part.title) {
                    Text("\(DiskSpace.format(part.actual)) of \(DiskSpace.capacity(part.virtual))")
                        .monospacedDigit()
                }
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isStaticText)
            }
            if usage.snapshotCount > 0 {
                LabeledContent("Snapshots (\(usage.snapshotCount))") {
                    Text("up to \(DiskSpace.format(usage.snapshotBytes))").monospacedDigit()
                }
            }
            LabeledContent("Together on this Mac") {
                Text("up to \(DiskSpace.format(usage.actualTotal))").monospacedDigit().fontWeight(.semibold)
            }
            if !usage.automatic.isEmpty {
                Button("Delete the app’s own snapshots (\(usage.automatic.count))…", role: .destructive) { deleting = true }
                    .disabled(locked)
                if library.running.contains(machine.id) {
                    Text("Shut down the machine to delete snapshots.").font(.caption).foregroundStyle(.secondary)
                }
            }
            Text("A disk takes room only for what has been written to it. A snapshot shares what the disk has not changed since, so the figures are the most each can take.")
                .font(.caption).foregroundStyle(.secondary)
        }
        .confirmationDialog("Delete the snapshots the app took by itself?", isPresented: $deleting) {
            Button("Delete", role: .destructive) { Task { await library.deleteAutomaticSnapshots(of: machine) } }
        } message: {
            Text("Those taken before a restore, before making a disk bigger, or on a schedule. Snapshots you took yourself stay. This cannot be undone.")
        }
    }
}

/// Everything notvm keeps on the Mac, by size, and which of it belongs to nobody.
///
/// A file is offered for the Trash only when everything that could claim it has been asked and none does: the list of
/// machines, those taken off it this session (they can be put back), what each was last started with, the images on top
/// of other images, and whoever has the file open. Where one of those cannot be read, nothing is offered.
struct StorageSurvey: Sendable, Equatable {
    /// What is asked of the app before the files are looked at.
    struct Claims: Sendable {
        var folder: URL
        var machines: [Machine]
        var removed: [Machine] = []
        /// Something is being copied, made or unpacked, into a file no machine lists yet.
        var busy = false
    }

    enum Kind: Sendable, Equatable { case disk, installer, leftover }

    /// Why a file stays.
    enum Kept: Sendable, Equatable {
        case used(String), removed(String), lastRun, under, inUse, recent, busy, unsure, linked
    }

    struct Item: Identifiable, Sendable, Equatable {
        var id: String { path }
        var path: String
        var kind: Kind
        /// What it takes on this Mac, with what is kept beside it.
        var bytes: Int64
        /// Nil where it may go to the Trash.
        var kept: Kept?
        var name: String { (path as NSString).lastPathComponent }
    }

    struct Use: Identifiable, Sendable, Equatable {
        var id: UUID
        var name: String
        var disks: Int64
        var snapshots: Int64
        var total: Int64 { disks + snapshots }
    }

    var machines: [Use] = []
    /// Disks no machine lists, installers and what is left of imports, the largest first.
    var items: [Item] = []
    /// A file that keeps any disk from being offered, where there is one.
    var doubt: String?

    var total: Int64 {
        machines.reduce(0) { $0 + $1.total } + items.reduce(0) { $0 + $1.bytes }
    }

    /// What is kept beside a disk, and goes where it goes.
    static let beside = [".nvram", ".tpm", ".identity", ".setup", ".suspend", ".suspend.partial", ".snapshots",
                         ".fingerprint"] + Library.macFiles
    static let diskEndings = ["img", "raw", "ndisk", "nenc"]
    /// A file written or put there this recently may still be being made, by a program that holds no lock on it.
    static let settled: TimeInterval = 600

    private struct File: Hashable {
        let device: Int32
        let number: UInt64
        init?(_ path: String) {
            var found = stat()
            guard stat(path, &found) == 0 else { return nil }
            (device, number) = (found.st_dev, found.st_ino)
        }
    }

    static func take(_ claims: Claims, now: Date = .now) -> StorageSurvey {
        var survey = StorageSurvey()
        let folder = claims.folder.resolvingSymlinksInPath()
        let places = ["Disks", "Installers", "Throwaways"].map {
            claims.folder.appendingPathComponent($0).resolvingSymlinksInPath()
        }

        // The list as it is on disk, which may hold what the app could not read.
        var listed = claims.machines
        let store = folder.appendingPathComponent("machines.json")
        if let data = try? Data(contentsOf: store), let saved = try? JSONDecoder().decode([Machine].self, from: data) {
            listed += saved
        } else {
            survey.doubt = store.path
        }

        var used: [File: Kept] = [:]
        var words: [(String, Kept)] = []
        var disks: [String] = []
        func claim(_ machine: Machine, _ why: Kept) {
            for path in [machine.disk, machine.secondDisk, machine.installer].compactMap({ $0 }) {
                if let file = File(path), used[file] == nil { used[file] = why }
            }
            disks += [machine.disk, machine.secondDisk].compactMap { $0 }
            // A path may also be in the options typed for a machine.
            let encoder = JSONEncoder()
            encoder.outputFormatting = .withoutEscapingSlashes
            if let data = try? encoder.encode(machine) { words.append((String(decoding: data, as: UTF8.self), why)) }
        }
        for machine in listed { claim(machine, .used(machine.name)) }
        for machine in claims.removed { claim(machine, .removed(machine.name)) }

        for entry in (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? [] {
            let path = folder.appendingPathComponent(entry).path
            if entry.hasPrefix("machines-unreadable-") {
                survey.doubt = path
            } else if entry.hasSuffix(".launched.json") {
                if let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
                   let started = try? JSONDecoder().decode(Machine.self, from: data) {
                    claim(started, .lastRun)
                } else {
                    survey.doubt = path
                }
            }
        }

        // What any image is on top of. notvm opens an image underneath only by a name beside or below the one on top,
        // or by a whole path where both are in the library, so these are all there can be.
        var under: Set<File> = []
        func look(_ path: String) {
            var found = stat()
            guard stat(path, &found) == 0, found.st_mode & S_IFMT == S_IFREG else { return }
            guard let handle = FileHandle(forReadingAtPath: path) else {
                survey.doubt = path
                return
            }
            defer { try? handle.close() }
            let head = [UInt8]((try? handle.read(upToCount: 4096)) ?? Data())
            guard head.count >= 44, head.starts(with: Array("NOTVMDSK".utf8)) else { return }
            let length = (0..<4).reduce(0) { $0 | Int(head[40 + $1]) << (8 * $1) }
            guard length > 0 else { return }
            guard 44 + length <= head.count, let name = String(bytes: head[44..<44 + length], encoding: .utf8) else {
                survey.doubt = path
                return
            }
            // A snapshot's copy is put back beside its disk, and names what is underneath from there.
            var base = URL(fileURLWithPath: path).deletingLastPathComponent()
            if let at = base.pathComponents.lastIndex(where: { $0.hasSuffix(".snapshots") }) {
                for _ in at..<base.pathComponents.count { base.deleteLastPathComponent() }
            }
            let below = name.hasPrefix("/") ? name : base.appendingPathComponent(name).path
            if let file = File(below), file != File(path) { under.insert(file) }
        }
        func walk(_ root: String) {
            guard FileManager.default.fileExists(atPath: root) else { return }
            guard let all = FileManager.default.enumerator(
                at: URL(fileURLWithPath: root), includingPropertiesForKeys: nil, options: [],
                errorHandler: { url, _ in
                    survey.doubt = url.path
                    return true
                }) else {
                survey.doubt = root
                return
            }
            for case let url as URL in all { look(url.path) }
        }
        for root in [folder] + places { walk(root.path) }
        for disk in Set(disks) {
            look(disk)
            walk(disk + ".snapshots")
        }

        func keeps(_ path: String, _ kind: Kind) -> Kept? {
            var found = stat()
            guard lstat(path, &found) == 0 else { return .unsure }
            let plain = found.st_mode & S_IFMT
            guard plain == S_IFDIR && kind == .leftover || plain == S_IFREG && found.st_nlink == 1 else { return .linked }
            if let file = File(path) {
                if let why = used[file] { return why }
                if under.contains(file) { return .under }
            }
            let name = "/" + (path as NSString).lastPathComponent
            let ends = [name + "\"", name + " ", name + ".snapshots/"]
            if let claimed = words.first(where: { word in ends.contains { word.0.contains($0) } }) {
                return claimed.1
            }
            // With all that is beside it, any of which may be being written.
            for file in [path] + beside.map({ path + $0 }) {
                for part in tree(file) {
                    // A snapshot goes with its disk, and may itself be a machine's disk or be underneath one.
                    if let inside = File(part) {
                        if let why = used[inside] { return why }
                        if under.contains(inside) { return .under }
                    }
                    if locked(part) { return .inUse }
                    var there = stat()
                    guard lstat(part, &there) == 0 else { continue }
                    let touched = max(there.st_mtimespec.tv_sec, there.st_ctimespec.tv_sec)
                    if now.timeIntervalSince1970 - TimeInterval(touched) < settled { return .recent }
                }
            }
            if claims.busy { return .busy }
            // An installer is nothing's base unless an image says so, which has been looked for. A throwaway copy
            // belongs to a machine, which may be one that could not be read.
            let installer = (path as NSString).deletingLastPathComponent == places[1].path
            return survey.doubt != nil && !installer ? .unsure : nil
        }

        func add(_ path: String, _ kind: Kind) {
            let bytes = ([path] + (kind == .disk ? beside.map { path + $0 } : [])).reduce(0) { $0 + taken($1) }
            survey.items.append(Item(path: path, kind: kind, bytes: bytes, kept: keeps(path, kind)))
        }

        let mine = Set(claims.machines.flatMap { [$0.disk, $0.secondDisk].compactMap { $0.flatMap(File.init) } })
        for (index, place) in places.enumerated() {
            for entry in (try? FileManager.default.contentsOfDirectory(atPath: place.path)) ?? [] {
                let path = place.appendingPathComponent(entry).path
                if index == 0 {
                    if entry.hasPrefix(".import-") || entry.hasPrefix(".incoming-") {
                        add(path, .leftover)
                    } else if !entry.hasPrefix("."), diskEndings.contains((entry as NSString).pathExtension.lowercased()),
                              File(path).map(mine.contains) != true {
                        add(path, .disk)
                    }
                } else if !entry.hasPrefix(".") {
                    add(path, .installer)
                }
            }
        }
        survey.items.sort { ($1.bytes, $0.path) < ($0.bytes, $1.path) }

        // A disk two machines have is counted once.
        var counted: Set<File> = []
        survey.machines = claims.machines.map { machine in
            var use = Use(id: machine.id, name: machine.name, disks: 0, snapshots: 0)
            for disk in [machine.disk, machine.secondDisk].compactMap({ $0 }) {
                guard let file = File(disk), counted.insert(file).inserted else { continue }
                use.disks += ([""] + beside.filter { $0 != ".snapshots" }).reduce(0) { $0 + taken(disk + $1) }
                use.snapshots += taken(disk + ".snapshots")
            }
            return use
        }
        survey.machines.sort { ($1.total, $0.name) < ($0.total, $1.name) }
        return survey
    }

    /// Whether a program holds the file's lock, as notvm does with a disk it runs or writes.
    private static func locked(_ path: String) -> Bool {
        let descriptor = open(path, O_RDONLY | O_NONBLOCK)
        guard descriptor >= 0 else { return false }
        defer { close(descriptor) }
        // Asked for alone, as a program that only reads holds a shared lock, which another shared one goes beside.
        if flock(descriptor, LOCK_EX | LOCK_NB) != 0 { return true }
        flock(descriptor, LOCK_UN)
        return false
    }

    /// `path`, and everything in it where it is a folder.
    private static func tree(_ path: String) -> [String] {
        [path] + ((try? FileManager.default.subpathsOfDirectory(atPath: path)) ?? []).map { path + "/" + $0 }
    }

    /// The room `path` takes, with all that is in it. A link takes only its own.
    static func taken(_ path: String) -> Int64 {
        tree(path).reduce(0) { total, part in
            var found = stat()
            return lstat(part, &found) == 0 ? total + Int64(found.st_blocks) * 512 : total
        }
    }
}
