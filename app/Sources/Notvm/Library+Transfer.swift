import AppKit
import CryptoKit
import Foundation

/// What one side tells the other of itself. A saved state goes only to the same chip and version of notvm.
struct TransferHost: Codable, Equatable, Sendable {
    var name: String
    var chip: String
    var version: String
    var cpus: Int
    var memoryGB: Int

    static var thisMac: TransferHost {
        var size = 0
        sysctlbyname("machdep.cpu.brand_string", nil, &size, nil, 0)
        var bytes = [CChar](repeating: 0, count: max(size, 1))
        sysctlbyname("machdep.cpu.brand_string", &bytes, &size, nil, 0)
        return TransferHost(
            name: Host.current().localizedName ?? "Mac", chip: String(cString: bytes),
            version: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "dev",
            cpus: ProcessInfo.processInfo.processorCount, memoryGB: max(Machine.mostMemoryGB, 2))
    }

    /// Whether a machine suspended on `sender` can carry on here.
    func canResume(_ machine: Machine, savedOn sender: TransferHost) -> Bool {
        chip == sender.chip && version == sender.version && machine.cpus <= cpus && machine.memoryGB <= memoryGB
    }
}

/// What a sending Mac offers, before any of the machine goes.
struct TransferOffer: Codable, Sendable {
    struct File: Codable, Sendable {
        /// Which file of the machine's this is: never a name or a path.
        var role: String
        var size: Int64
        var held: Int64
        var seconds: Int
        var nanoseconds: Int
    }
    var id: String
    /// What tells one state of the machine from another, so that the same is not sent twice.
    var stamp: Data
    var settings: Data
    var files: [File]
    var piece: Int
}

struct TransferReply: Codable {
    var refusal: String?
    /// The receiver has this very machine already, and whether it has been started there.
    var have: Bool?
    var started: Bool?
    /// The checksums of the pieces that are there from a try that did not finish, by role.
    var partial: [String: [Data]]?
}

private struct TransferEnd: Codable {
    var digests: [String: Data]
}

private struct TransferDone: Codable {
    var problem: String?
}

private struct TransferNews: Codable {
    var started: Bool
}

/// What this library knows of machines that went to another Mac or came from one.
struct TransferMarks: Codable, Equatable {
    struct Sent: Codable, Equatable {
        var to: String
        var at: Date
        var started = false
    }
    struct Received: Codable, Equatable {
        var machine: UUID
        var stamp: Data
        /// The copy has run: a start that failed at once does not count, as the original is still needed then.
        var ran: Bool?
    }
    /// How long a copy has to run to count as started, where it has not ended well.
    static let ranLongEnough: TimeInterval = 30
    var sent: [String: Sent] = [:]
    var received: [String: Received] = [:]
}

extension Library {
    private var marksFile: URL { folder.appendingPathComponent("transfers.json") }

    var transferMarks: TransferMarks {
        _ = stateRevision
        guard let data = try? Data(contentsOf: marksFile) else { return TransferMarks() }
        return (try? JSONDecoder().decode(TransferMarks.self, from: data)) ?? TransferMarks()
    }

    private func mark(_ change: (inout TransferMarks) -> Void) {
        var marks = transferMarks
        change(&marks)
        try? JSONEncoder().encode(marks).write(to: marksFile, options: .atomic)
        stateRevision += 1
    }

    /// Where the machine went, if it went to another Mac.
    func sentMark(of id: UUID) -> TransferMarks.Sent? {
        transferMarks.sent[id.uuidString]
    }

    func forgetSentMark(of id: UUID) {
        mark { $0.sent[id.uuidString] = nil }
    }

    static func sentStartQuestion(_ words: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = String(localized: "Start it on this Mac too?")
        alert.informativeText = words
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.addButton(withTitle: String(localized: "Start Here Anyway"))
        return alert
    }

    static func sentStartWords(_ name: String, to mac: String) -> String {
        String(localized: """
            “\(name)” went to “\(mac)”, and running both would be the same machine twice.
            """)
    }

    /// Whether a machine that went to another Mac may start here. The person is asked once, and a yes forgets the mark;
    /// what starts by itself is refused in the same words.
    func mayStartSent(_ machine: Machine, unattended: Bool) -> Bool {
        guard let sent = sentMark(of: machine.id) else { return true }
        let words = Self.sentStartWords(machine.name, to: sent.to)
        if unattended {
            alert(String(localized: "Cannot start “\(machine.name)”"), words)
            return false
        }
        guard confirmSentStart(words) else { return false }
        forgetSentMark(of: machine.id)
        return true
    }

    /// The files a machine is made of, each by the role it has on the other Mac.
    private func transferred(_ machine: Machine, state: Bool) -> [(role: String, file: URL)] {
        var parts: [(String, String)] = [("disk", machine.disk)]
        if let second = exportedSecondDisk(of: machine) { parts.append(("second", second.path)) }
        var files: [(String, URL)] = []
        for (role, path) in parts {
            for suffix in [""] + Self.exportedBeside {
                let file = URL(fileURLWithPath: path + suffix)
                // A disk that is a link goes as what it points at; what is kept beside has to be a plain file.
                if suffix.isEmpty { files.append((role, file.resolvingSymlinksInPath())) }
                else if Self.isPlainFile(file) { files.append((role + suffix, file)) }
            }
        }
        if state { files.append(("disk.suspend", URL(fileURLWithPath: Self.savedState(of: machine.disk)))) }
        return files
    }

    /// The settings as they go: names instead of paths, and nothing that is this Mac's.
    private func transferredSettings(_ machine: Machine) -> Machine {
        var settings = machine
        settings.disk = "disk." + Self.ending(of: machine.disk)
        (settings.installer, settings.share, settings.advanced.profile) = (nil, nil, nil)
        settings.rendererCrashes = nil
        settings.secondDisk = exportedSecondDisk(of: machine).map { "second." + Self.ending(of: $0.path) }
        return settings
    }

    /// Whether the machine has the same hardware once it is on `other`. A saved state has no other.
    private func arrivesAsItIs(_ machine: Machine, on other: TransferHost) -> Bool {
        var there = transferredSettings(machine).imported()
        (there.id, there.name, there.disk) = (machine.id, machine.name, machine.disk)
        there.secondDisk = exportedSecondDisk(of: machine) == nil ? nil : machine.secondDisk
        // Typed names do not travel, and the launch record, which a changed setting is put back from, stays behind.
        return there.arguments(firmware: "f", capture: "c") == machine.arguments(firmware: "f", capture: "c")
            && there.hardwareProfile == machine.hardwareProfile && asLaunched(machine) == nil && launchRecord(of: machine.id)?.safeStart != true
            // The setup screen's choices go over those arguments, and are written again on the other side.
            && SetupChoices.keptWhole(
                at: URL(fileURLWithPath: machine.disk + ".setup"), cores: other.cpus, memoryMB: other.memoryGB * 1024)
    }

    private nonisolated static func offerFile(_ role: String, _ file: URL) throws -> TransferOffer.File {
        var found = stat()
        guard stat(file.path, &found) == 0, found.st_mode & S_IFMT == S_IFREG else { throw TransferFiles.failure() }
        return TransferOffer.File(
            role: role, size: Int64(found.st_size), held: Int64(found.st_blocks) * 512,
            seconds: found.st_mtimespec.tv_sec, nanoseconds: found.st_mtimespec.tv_nsec)
    }

    private nonisolated static func stamp(of files: [TransferOffer.File]) -> Data {
        var hash = SHA256()
        for file in files {
            hash.update(data: Data("\(file.role) \(file.size) \(file.seconds).\(file.nanoseconds)\n".utf8))
        }
        return Data(hash.finalize())
    }

    /// The words another Mac sent, fit to be shown here.
    private nonisolated static func theirWords(_ words: String) -> String {
        String(words.unicodeScalars.filter { $0.properties.generalCategory != .control }.prefix(300).map(Character.init))
    }

    /// Why the machine cannot be sent as it is now, or nil.
    func whyNotSendable(_ machine: Machine) -> String? {
        if running.contains(machine.id) || Self.inUse(machine.disk) {
            return String(localized: "Shut “\(machine.name)” down or suspend it first.")
        }
        if activity[machine.id] != nil { return String(localized: "“\(machine.name)” is busy.") }
        if let second = exportedSecondDisk(of: machine), Self.inUse(second.path) {
            return String(localized: "The second disk is in use by a running machine. Shut that machine down first.")
        }
        return nil
    }

    /// Send a machine over a link that `connect` connects, or that is connected already. `leaveBehind` is asked first,
    /// where something of the machine cannot go. `shutDown` is asked when the saved state cannot go: whether to
    /// send the machine as if it had been shut down. `sent` is called once the other side has all of it, after which
    /// this waits until the machine has been started there or the connection ends.
    func sendMachine(
        _ id: UUID, over link: TransferLink, code: String, host: TransferHost = .thisMac,
        piece: Int = TransferFiles.piece, keepAlive: Duration = .seconds(5),
        connect: @MainActor () async throws -> Void = {},
        leaveBehind: @MainActor (String) async -> Bool = { _ in false },
        shutDown: @MainActor (String) async -> Bool, progress: @escaping @MainActor (Double) -> Void,
        sent: @MainActor (String) -> Void = { _ in }, used: @MainActor () -> Void = {}
    ) async throws {
        defer { link.close() }
        guard let machine = machines.first(where: { $0.id == id }) else { return }
        if let why = whyNotSendable(machine) { throw TransferError.refused(why) }
        for part in [machine.disk, exportedSecondDisk(of: machine)?.path].compactMap({ $0 })
        where machine.system != .macos && part.hasSuffix(".ndisk") {
            guard let info = await tool(["img", "info", part]), !info.contains("on top of") else {
                throw TransferError.refused(String(localized:
                    "This disk is kept on top of another image, which would be left behind. Duplicate the machine with “notvm img convert” first."))
            }
        }
        // As an export does, and before anything is said to the other Mac, which does not wait long. The saved state
        // has a question of its own.
        let left = exportWarnings(for: machine, savedState: false)
        if !left.isEmpty {
            guard await leaveBehind(left.joined(separator: "\n\n")) else {
                throw TransferError.refused(String(localized: "Nothing was sent."))
            }
            if let why = whyNotSendable(machine) { throw TransferError.refused(why) }
        }
        try await connect()
        activity[id] = String(localized: "Sending…")
        var busy = true
        defer { if busy { activity[id] = nil } }

        try await TransferPairing.initiate(link, code: code, opening: { await used() })
        let welcome = try JSONDecoder().decode(TransferHost.self, from: try await link.receive(most: 4096))
        let other = Self.theirWords(welcome.name)
        var state = false
        if isSuspended(machine) {
            state = welcome.canResume(machine, savedOn: host) && arrivesAsItIs(machine, on: welcome)
            if !state {
                let why = String(localized: """
                    The saved state of “\(machine.name)” can only carry on on the same chip with the same notvm, and with \
                    nothing of the machine left behind, such as a shared folder or an installer. Sent to “\(other)”, it \
                    starts as if it had been shut down by cutting its power.
                    """)
                guard await shutDown(why) else { throw TransferError.refused(String(localized: "Nothing was sent.")) }
            }
        }
        let parts = transferred(machine, state: state)
        let files = try parts.map { try Self.offerFile($0.role, $0.file) }
        let offer = TransferOffer(
            id: id.uuidString, stamp: Self.stamp(of: files),
            settings: try JSONEncoder().encode(transferredSettings(machine)), files: files, piece: piece)
        try await link.send(JSONEncoder().encode(offer))
        let reply = try JSONDecoder().decode(
            TransferReply.self, from: try await link.receive(most: 64 << 20, timeout: 3600))
        if let refusal = reply.refusal { throw TransferError.refused(Self.theirWords(refusal)) }

        if reply.have != true {
            try await Self.upload(
                parts, offer, partial: reply.partial ?? [:], over: link, keepAlive: keepAlive, progress: progress)
            let done = try JSONDecoder().decode(
                TransferDone.self, from: try await link.receive(most: 4096, timeout: 3600))
            if let problem = done.problem { throw TransferError.refused(Self.theirWords(problem)) }
        }
        mark { marks in
            let started = reply.started == true || marks.sent[id.uuidString]?.started == true
            marks.sent[id.uuidString] = .init(to: other, at: Date(), started: started)
        }
        busy = false
        activity[id] = nil
        sent(other)
        if reply.started == true { return }
        // Until it has been started over there. The connection ending first leaves the mark as it is.
        while let data = try? await link.receive(most: 256, timeout: 30),
              let news = try? JSONDecoder().decode(TransferNews.self, from: data) {
            if news.started {
                mark { $0.sent[id.uuidString]?.started = true }
                return
            }
        }
    }

    /// The pieces the other side has not got, and the checksum of each whole file.
    private nonisolated static func upload(
        _ parts: [(role: String, file: URL)], _ offer: TransferOffer, partial: [String: [Data]],
        over link: TransferLink, keepAlive: Duration, progress: @escaping @MainActor (Double) -> Void
    ) async throws {
        var said = ContinuousClock.now
        let total = max(1, offer.files.reduce(Int64(0)) { $0 + $1.size })
        var passed: Int64 = 0
        var shown = 0
        var digests: [String: Data] = [:]
        for (index, part) in parts.enumerated() {
            let source = try TransferFiles.Source(part.file, piece: offer.piece)
            guard source.size == offer.files[index].size else { throw changed() }
            let theirs = partial[part.role] ?? []
            var all = SHA256()
            for piece in 0..<source.count {
                try Task.checkCancellation()
                let read = try source.read(piece)
                all.update(data: read.hash)
                let offset = Int64(piece) * Int64(offer.piece)
                // An empty piece past what they have needs no word: the file is made its full length at the end.
                if piece >= theirs.count ? read.bytes != nil : theirs[piece] != read.hash {
                    var frame = Data([UInt8(index), read.bytes == nil ? 1 : 0])
                    var big = UInt64(offset).bigEndian
                    frame.append(Data(bytes: &big, count: 8))
                    if let bytes = read.bytes { frame.append(bytes) }
                    try await link.send(frame)
                    said = .now
                } else if ContinuousClock.now - said >= keepAlive {
                    // What they have already takes a while to read through, and silence is taken for a lost Mac.
                    try await link.send(Data([254]))
                    said = .now
                }
                passed += min(Int64(offer.piece), source.size - offset)
                let now = Int(passed * 1000 / total)
                if now != shown {
                    shown = now
                    await progress(Double(now) / 1000)
                }
            }
            digests[part.role] = Data(all.finalize())
        }
        // A machine started from a terminal meanwhile would have the other side get a disk of two ages.
        let now = try parts.map { try offerFile($0.role, $0.file) }
        guard stamp(of: now) == offer.stamp else { throw changed() }
        try await link.send(Data([255]) + JSONEncoder().encode(TransferEnd(digests: digests)))
    }

    private nonisolated static func changed() -> TransferError {
        .refused(String(localized: "The machine changed while it was being sent. Send it again."))
    }

    /// The roles a file may arrive under.
    nonisolated static var transferRoles: Set<String> {
        Set(["disk", "second"].flatMap { part in ([""] + exportedBeside).map { part + $0 } } + ["disk.suspend"])
    }

    /// Why an offer is not to be believed, or nil. Sizes, counts and roles come from the other side.
    nonisolated static func whyOfferIsNonsense(_ offer: TransferOffer) -> Bool {
        let roles = offer.files.map(\.role)
        return UUID(uuidString: offer.id) == nil || !(4096...(8 << 20)).contains(offer.piece)
            || !roles.contains("disk") || Set(roles).count != roles.count || !Set(roles).isSubset(of: transferRoles)
            || offer.files.contains { file in
                !(0...(1 << 42)).contains(file.size) || file.held < 0 || file.held > file.size + (1 << 20)
                    || !(0..<1_000_000_000).contains(file.nanoseconds)
                    // Above this the number of pieces is more than a reply can hold.
                    || file.size / Int64(offer.piece) > 1 << 20
            }
    }

    private func staging(_ id: String) -> URL { disks.appendingPathComponent(".incoming-\(id)") }

    /// Take a machine from a connected link. `code` is the one this Mac shows. The new machine's id, once it is listed.
    /// Afterwards `waiting` goes on until the machine has been started here and the sender has been told.
    func receiveMachine(
        over link: TransferLink, code: String, host: TransferHost = .thisMac,
        progress: @escaping @MainActor (Double) -> Void, arrived: @MainActor (UUID) -> Void = { _ in },
        every: Duration = .seconds(3), quiet: Double = 30
    ) async throws {
        defer { link.close() }
        try await TransferPairing.respond(link, code: code)
        try await link.send(JSONEncoder().encode(host))
        // The person may be asked about a saved state before the offer comes.
        let offer = try JSONDecoder().decode(TransferOffer.self, from: try await link.receive(most: 1 << 20, timeout: 600))
        guard !Self.whyOfferIsNonsense(offer),
              let settings = try? JSONDecoder().decode(Machine.self, from: offer.settings) else {
            throw TransferError.nonsense
        }
        let id: UUID
        if let have = transferMarks.received[offer.id], have.stamp == offer.stamp,
           machines.contains(where: { $0.id == have.machine }) {
            id = have.machine
            try await link.send(JSONEncoder().encode(TransferReply(have: true, started: hasStarted(id))))
            arrived(id)
            if hasStarted(id) { return }
        } else {
            id = try await take(offer, settings, over: link, quiet: quiet, progress: progress)
            arrived(id)
        }
        // While the window stays open: say now and then that this side is there, and when the machine has started.
        while !Task.isCancelled {
            let started = hasStarted(id)
            try await link.send(JSONEncoder().encode(TransferNews(started: started)))
            if started { return }
            try await Task.sleep(for: every)
        }
    }

    private func hasStarted(_ id: UUID) -> Bool {
        if running.contains(id) { noteTransferRun(id, status: nil) }
        return transferMarks.received.values.contains { $0.machine == id && $0.ran == true }
    }

    /// Note that a machine which came from another Mac has run: it ended well, or has been up for a while.
    func noteTransferRun(_ id: UUID, status: Int32?) {
        guard status == 0 || since[id].map({ -$0.timeIntervalSinceNow >= TransferMarks.ranLongEnough }) == true,
              let (offer, received) = transferMarks.received.first(where: { $0.value.machine == id }),
              received.ran != true
        else { return }
        mark { $0.received[offer]?.ran = true }
    }

    /// The part of receiving in which the files come and the machine is made of them.
    private func take(
        _ offer: TransferOffer, _ settings: Machine, over link: TransferLink, quiet: Double,
        progress: @escaping @MainActor (Double) -> Void
    ) async throws -> UUID {
        let folder = staging(offer.id)
        do {
            try FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
            if !Self.exists(folder) {
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false,
                                                        attributes: [.posixPermissions: 0o700])
            }
        } catch {
            try await refuse(link, error.localizedDescription)
        }
        var found = stat()
        guard lstat(folder.path, &found) == 0, found.st_mode & S_IFMT == S_IFDIR else {
            try await refuse(link, String(localized: "What had arrived so far is not a folder."))
        }
        // Room for all of it, or nothing is begun.
        let volume = diskVolume
        let there = CopyRoom.bytes(offer.files.map { folder.appendingPathComponent($0.role).path }, held: volume.sparse)
        let needed = offer.files.reduce(Int64(0)) { Downloads.adding($0, volume.sparse ? $1.held : $1.size) }
        if let why = CopyRoom.refusal(needed: max(0, needed - there), on: volume) {
            try await refuse(link, why)
        }
        if let largest = volume.largest, offer.files.contains(where: { $0.size > largest }) {
            try await refuse(link, String(localized: "The drive “\(volume.name)” cannot hold a file as large as the disk."))
        }
        let message = String(localized: "Receiving a machine…")
        working.append(message)
        defer { finished(message) }
        let partial = try await Self.present(offer, in: folder)
        try await link.send(JSONEncoder().encode(TransferReply(partial: partial)))
        do {
            try await Self.download(offer, to: folder, over: link, quiet: quiet, progress: progress)
        } catch TransferError.refused(let why) {
            // Told, where the connection still stands.
            try? await link.send(JSONEncoder().encode(TransferDone(problem: why)))
            throw TransferError.refused(why)
        }
        guard let id = await adoptReceived(offer, settings, from: folder) else {
            let why = problem ?? String(localized: "The machine could not be made of what arrived.")
            try? await link.send(JSONEncoder().encode(TransferDone(problem: why)))
            throw TransferError.refused(why)
        }
        mark { $0.received[offer.id] = .init(machine: id, stamp: offer.stamp) }
        try? FileManager.default.removeItem(at: folder)
        try await link.send(JSONEncoder().encode(TransferDone()))
        return id
    }

    private func refuse(_ link: TransferLink, _ why: String) async throws -> Never {
        try await link.send(JSONEncoder().encode(TransferReply(refusal: why)))
        throw TransferError.refused(why)
    }

    /// The checksums of what is there of each file from an earlier try.
    private nonisolated static func present(_ offer: TransferOffer, in folder: URL) async throws -> [String: [Data]] {
        var partial: [String: [Data]] = [:]
        for file in offer.files {
            let at = folder.appendingPathComponent(file.role)
            guard isPlainFile(at) else {
                if exists(at) { try FileManager.default.removeItem(at: at) }
                continue
            }
            let source = try TransferFiles.Source(at, piece: offer.piece)
            if source.size > file.size { try TransferFiles.Sink(at).truncate(to: file.size) }
            let kept = try TransferFiles.Source(at, piece: offer.piece)
            partial[file.role] = try (0..<kept.count).map { try kept.read($0).hash }
        }
        return partial
    }

    /// The pieces, then each file's checksum against what is on the drive.
    private nonisolated static func download(
        _ offer: TransferOffer, to folder: URL, over link: TransferLink, quiet: Double,
        progress: @escaping @MainActor (Double) -> Void
    ) async throws {
        let sinks = try offer.files.map { try TransferFiles.Sink(folder.appendingPathComponent($0.role)) }
        let held = offer.files.reduce(Int64(0)) { $0 + $1.held }
        // No more bytes than were said to be there: what the room was looked at for.
        var allowed = held + max(64 << 20, held / 8) + Int64(offer.piece) * Int64(offer.files.count)
        let total = max(1, offer.files.reduce(Int64(0)) { $0 + $1.size })
        var reached = [Int64](repeating: 0, count: offer.files.count)
        var frames = 0
        var shown = 0
        while true {
            let frame = try await link.receive(most: max(offer.piece + 10, 1 << 16), timeout: quiet)
            guard let kind = frame.first else { throw TransferError.nonsense }
            // Only to say that the sender is still there.
            if kind == 254 && frame.count == 1 { continue }
            if kind == 255 {
                let end = try JSONDecoder().decode(TransferEnd.self, from: Data(frame.dropFirst()))
                for (index, file) in offer.files.enumerated() {
                    try sinks[index].truncate(to: file.size)
                    let at = folder.appendingPathComponent(file.role)
                    guard try TransferFiles.Source(at, piece: offer.piece).digest() == end.digests[file.role] else {
                        throw TransferError.refused(String(localized:
                            "What arrived is not what was sent. Send it again; only the wrong parts go."))
                    }
                    try sinks[index].finish(seconds: file.seconds, nanoseconds: file.nanoseconds)
                }
                return
            }
            let index = Int(kind)
            guard frame.count >= 10, index < sinks.count, frame[frame.startIndex + 1] <= 1 else {
                throw TransferError.nonsense
            }
            let zeros = frame[frame.startIndex + 1] == 1
            let offset = frame.dropFirst(2).prefix(8).reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
            let size = offer.files[index].size
            guard offset < UInt64(size), offset % UInt64(offer.piece) == 0 else { throw TransferError.nonsense }
            let length = Int(min(Int64(offer.piece), size - Int64(offset)))
            let bytes = zeros ? nil : Data(frame.dropFirst(10))
            guard frame.count == 10 + (zeros ? 0 : length) else { throw TransferError.nonsense }
            if let bytes {
                allowed -= Int64(bytes.count)
                guard allowed >= 0 else { throw TransferError.nonsense }
            }
            frames += 1
            if frames % 64 == 0, let free = DiskVolume.holding(folder).free, free < CopyRoom.spare {
                throw TransferError.refused(String(localized: "There is not enough room for the machine."))
            }
            try sinks[index].write(bytes, length: length, at: Int64(offset))
            reached[index] = max(reached[index], Int64(offset) + Int64(length))
            let now = Int(reached.reduce(0, +) * 1000 / total)
            if now != shown {
                shown = now
                await progress(Double(now) / 1000)
            }
        }
    }

    /// What arrived, laid out as an unpacked export and taken in the same way, with the same distrust.
    private func adoptReceived(_ offer: TransferOffer, _ settings: Machine, from folder: URL) async -> UUID? {
        var settings = settings
        settings.disk = "disk." + Self.ending(of: settings.disk)
        settings.secondDisk = offer.files.contains { $0.role == "second" }
            ? "second." + Self.ending(of: settings.secondDisk ?? "") : nil
        let made = folder.appendingPathComponent("adopt")
        try? FileManager.default.removeItem(at: made)
        do {
            try FileManager.default.createDirectory(at: made, withIntermediateDirectories: false)
            for file in offer.files {
                let part = file.role.hasPrefix("disk") ? settings.disk : settings.secondDisk
                guard let part else { continue }
                let suffix = file.role.drop { $0 != "." }
                try FileManager.default.moveItem(
                    at: folder.appendingPathComponent(file.role), to: made.appendingPathComponent(part + suffix))
            }
            try JSONEncoder().encode(settings).write(to: made.appendingPathComponent(Self.exportedSettings))
        } catch {
            problem = error.localizedDescription
            return nil
        }
        guard let id = await adopt(staging: made, from: String(localized: "What the other Mac sent")),
              let machine = machines.first(where: { $0.id == id }) else { return nil }
        let state = made.appendingPathComponent(settings.disk + ".suspend")
        if Self.isPlainFile(state) {
            try? FileManager.default.moveItem(atPath: state.path, toPath: Self.savedState(of: machine.disk))
            stateRevision += 1
        }
        return id
    }

    /// What tries that did not finish have left, and take away again.
    var unfinishedTransfers: [URL] {
        let found = try? FileManager.default.contentsOfDirectory(at: disks, includingPropertiesForKeys: nil)
        return (found ?? []).filter { $0.lastPathComponent.hasPrefix(".incoming-") }
    }

    func discardUnfinishedTransfers() {
        for folder in unfinishedTransfers { try? FileManager.default.removeItem(at: folder) }
        stateRevision += 1
    }
}
