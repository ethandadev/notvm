import AppKit

/// Making disks, the second disk, making a disk bigger, and the USB drives of a running machine.
extension Library {
    /// Give `machine` the disk the user chose as its second one, or say why not: the machine writes to it as a raw
    /// disk, which would destroy another program's image.
    func secondDisk(_ file: URL, for machine: inout Machine) {
        guard !Self.isForeign(file), !Self.isPacked(file) else {
            problem = String(localized: """
                \(file.lastPathComponent) cannot be a second disk as it is. Copy the disk out of the other program's \
                image first, with “notvm img import”.
                """)
            return
        }
        guard !DiskPassword.isNeeded(file.path) else {
            problem = Self.noEncryptedSecondDisk(file.path)
            return
        }
        machine.secondDisk = file.path
    }

    static func noEncryptedSecondDisk(_ path: String) -> String {
        let name = (path as NSString).lastPathComponent
        return String(localized: "\(name) is encrypted, and the app cannot use an encrypted disk as a second disk.")
    }

    /// Whether the file is another program's kind of disk, whatever it is called: qcow2, VMDK, VDI, VHD or VHDX.
    nonisolated static func isPacked(_ disk: URL) -> Bool {
        holds(["QFI\u{FB}", "KDMV", "# Disk DescriptorFile", "COWD", "conectix", "vhdxfile"], disk)
            || isUnrunFixedVHD(disk)
    }

    /// Give `machine` the file the user chose as its USB drive, or say why not: a fixed VHD would be written to as a
    /// raw disk. One it has already is not asked about.
    func installer(_ file: URL, for machine: inout Machine) {
        guard file.pathExtension.lowercased() != "vhd", !Self.endsAsFixedVHD(file) else {
            problem = String(localized: """
                \(file.lastPathComponent) cannot be attached as it is. Copy the disk out of it first, with \
                “notvm img import”.
                """)
            return
        }
        machine.installer = file.path
    }

    /// A machine with an empty disk of `gigabytes`, which takes up space only as it is written to. It passes for
    /// `model`, one of `Model.all`; a macOS machine is a Mac whatever it is told.
    func create(
        name: String, system: Machine.System, gigabytes: Int, installer: URL?, model: String? = Settings.newModel
    ) -> UUID? {
        var machine = newMachine(name: name, system: system, installer: installer, model: model)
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
        // A Mac's disk is as large as its file, which is all `notvm-mac` goes by.
        if system != .macos { machine.diskBytes = UInt64(gigabytes) << 30 }
        machines.append(machine)
        save()
        if !volume.sparse { fill(machine, to: UInt64(gigabytes) << 30, on: volume) }
        return machine.id
    }

    /// A new machine as the settings have it, still without a disk.
    func newMachine(name: String, system: Machine.System, installer: URL?, model: String? = Settings.newModel) -> Machine {
        var machine = Machine(name: name, system: system, disk: "")
        (machine.cpus, machine.memoryGB) = (Settings.newCPUs, Settings.newMemory)
        if system != .macos, let model {
            machine.identity = Identity(model: model)
            (machine.cpus, machine.memoryGB) = Settings.newSize(for: model)
        }
        machine.installer = installer?.path
        // With the graphics adapter, OpenBSD goes on writing to the screen the firmware set up once that is no longer
        // the one shown, and its installer is never seen.
        if let installer, Machine.System.isOpenBSD(installer.lastPathComponent) { machine.graphics = false }
        return machine
    }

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

    /// A name in the library's disk folder for the second disk of the machine called `name`, with nothing there yet.
    func freeDataDisk(for name: String, ending: String) -> URL {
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
    func isInDisks(_ path: String) -> Bool {
        URL(fileURLWithPath: path).resolvingSymlinksInPath().deletingLastPathComponent().path
            == disks.resolvingSymlinksInPath().path
    }

    /// The other machines of `among`, the listed ones unless said, that have `machine`'s second disk, as their disk or
    /// their second one.
    func alsoUsingSecondDisk(of machine: Machine, among: [Machine]? = nil) -> [Machine] {
        guard let second = machine.secondDisk else { return [] }
        let path = Self.standardized(second)
        return (among ?? machines).filter { other in
            other.id != machine.id
                && [other.disk, other.secondDisk].contains { $0.map(Self.standardized) == path }
        }
    }

    static func standardized(_ path: String) -> String {
        URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
    }

    /// Make a raw disk bigger. The system inside must then be told to use the room. Where that takes a while, the
    /// task that is at it.
    @discardableResult
    func grow(_ machine: Machine, toGigabytes size: Int) -> Task<Void, Never>? {
        guard !running.contains(machine.id), !busy.contains(machine.id) else { return nil }
        if DiskPassword.isNeeded(machine.disk) { return growEncrypted(machine, toGigabytes: size) }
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
        guard disk.pathExtension != "ndisk", !DiskPassword.isNeeded(disk.path), stat(machine.disk, &found) == 0 else { return nil }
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
}

/// What the app has attached to, or ejected from, one run of a machine. It is kept in the library's folder, so that it
/// is still known when the app is opened again. A run is told by its process: a machine that restarts or resumes goes
/// on in a new one, which has the drives it was started with and no others.
struct DriveRecord: Codable, Equatable {
    var run: Int32
    var attached: [String] = []
    /// Those of `attached` the machine could write to when they were plugged in, wherever their files have gone since.
    var writable: [String] = []
    /// The installer image the run was started with, once ejected.
    var ejected: String?
}

/// A USB drive that is in a running machine now.
struct Drive: Identifiable, Equatable {
    var path: String
    /// The installer image the machine was started with, which the next start attaches again.
    var installer: Bool
    var writable: Bool
    var id: String { path }
}

extension Library {
    func driveFile(of id: UUID) -> URL { folder.appendingPathComponent("\(id.uuidString).drives.json") }

    private func driveRecord(of id: UUID) -> DriveRecord? {
        guard let run = statuses[id]?.pid else { return nil }
        let kept = (try? Data(contentsOf: driveFile(of: id)))
            .flatMap { try? JSONDecoder().decode(DriveRecord.self, from: $0) }
        return kept?.run == run ? kept : DriveRecord(run: run)
    }

    private func keep(_ record: DriveRecord, of id: UUID) {
        try? JSONEncoder().encode(record).write(to: driveFile(of: id), options: .atomic)
        stateRevision += 1
    }

    /// As the engine decides it (`usb_disk.rs`): an `.iso` is a CD, and a file that cannot be written is read-only.
    /// A file that is no longer there is taken for writable, so that ejecting its drive still asks.
    static func isWritableDrive(_ path: String) -> Bool {
        URL(fileURLWithPath: path).pathExtension.lowercased() != "iso"
            && (FileManager.default.isWritableFile(atPath: path) || !FileManager.default.fileExists(atPath: path))
    }

    /// The drive images in a running machine: the installer it was started with, where the app knows of one, and what
    /// was attached since. USB sticks of files are not among them.
    func drives(of id: UUID) -> [Drive] {
        _ = stateRevision
        guard running.contains(id), let record = driveRecord(of: id) else { return [] }
        var found: [Drive] = []
        if let installer = runRecord(of: id)?.installer, installer != record.ejected {
            found.append(Drive(path: installer, installer: true, writable: Self.isWritableDrive(installer)))
        }
        found += record.attached.map { Drive(path: $0, installer: false, writable: record.writable.contains($0)) }
        return found
    }

    /// Why `file` is not to be attached to the running machine `id`, as far as the app can tell. The engine turns down
    /// more: an image another program holds, another program's kind of disk, a free port that there is not.
    func whyNotAttached(_ file: URL, to id: UUID) -> String? {
        let name = file.lastPathComponent
        guard Control.isOneLine(file.path) else {
            return String(localized: "A name with a line break in it cannot be attached. Rename the file.")
        }
        guard !suspending.contains(id) else { return String(localized: "The machine is being suspended.") }
        let path = Self.standardized(file.path)
        if let owner = machines.first(where: { machine in
            [machine.disk, machine.secondDisk].contains { $0.map(Self.standardized) == path }
        }) {
            return owner.id == id
                ? String(localized: "“\(name)” is one of this machine’s own disks, which it already has.")
                : String(localized: """
                    “\(name)” is a disk of “\(owner.name)”. Two machines writing to one disk would destroy it.
                    """)
        }
        if drives(of: id).contains(where: { Self.standardized($0.path) == path }) {
            return String(localized: "“\(name)” is attached already.")
        }
        return nil
    }

    /// Plug the image `file` into the running machine as a USB drive.
    func attachDrive(_ file: URL, to id: UUID) async {
        guard running.contains(id), let machine = machines.first(where: { $0.id == id }) else { return }
        let cannot = String(localized: "Cannot attach to “\(machine.name)”")
        if let why = whyNotAttached(file, to: id) {
            alert(cannot, why)
            return
        }
        let answer = await control(machine.disk, "attach \(file.path)", 10_000)
        guard answer == "ok" else {
            alert(cannot, Self.driveComplaint(answer))
            return
        }
        guard var record = driveRecord(of: id) else { return }
        // The installer put back is the one it was started with again.
        if record.ejected == file.path {
            record.ejected = nil
        } else {
            record.attached.append(file.path)
            if Self.isWritableDrive(file.path) { record.writable.append(file.path) }
        }
        keep(record, of: id)
    }

    /// Pull a drive out of the running machine.
    func ejectDrive(_ drive: Drive, from id: UUID) async {
        guard running.contains(id), let machine = machines.first(where: { $0.id == id }) else { return }
        let answer = await control(machine.disk, "detach \(drive.path)", 10_000)
        // One that is out already, pulled out from a terminal, only has to leave the list.
        guard answer == "ok" || answer == "that file is not attached" else {
            alert(String(localized: "Cannot eject from “\(machine.name)”"), Self.driveComplaint(answer))
            return
        }
        guard var record = driveRecord(of: id) else { return }
        record.attached.removeAll { $0 == drive.path }
        record.writable.removeAll { $0 == drive.path }
        if drive.installer { record.ejected = drive.path }
        keep(record, of: id)
    }

    /// What a machine said against attaching or ejecting, in the app's words where the engine's would puzzle.
    static func driveComplaint(_ answer: String?) -> String {
        guard let answer else { return String(localized: "It is not responding. Try again, or use Force Stop.") }
        if answer == "no USB port is free" { return String(localized: "No USB port is free. Eject a drive first.") }
        if answer.hasSuffix("is in use by another notvm") {
            return String(localized: "Another machine is using that image.")
        }
        return complaint(answer)
    }

    /// Ask which image to attach, and attach it.
    func chooseDrive(for id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }), running.contains(id) else { return }
        let panel = NSOpenPanel()
        panel.message = String(localized: "Choose a disc or disk image to plug into “\(machine.name)”.")
        panel.prompt = String(localized: "Attach")
        guard panel.runModal() == .OK, let file = panel.url else { return }
        Task { await attachDrive(file, to: id) }
    }

    /// Eject, after a warning where the machine can have written to the drive.
    func ejectDriveWithWarning(_ drive: Drive, from id: UUID) {
        if drive.writable {
            let alert = NSAlert()
            let name = (drive.path as NSString).lastPathComponent
            alert.messageText = String(localized: "Eject “\(name)”?")
            alert.informativeText = String(localized: """
                Eject it inside the machine first, as with a real drive. What the system has not yet written to it is \
                lost.
                """)
            alert.addButton(withTitle: String(localized: "Eject"))
            alert.addButton(withTitle: String(localized: "Cancel"))
            guard alert.runModal() == .alertFirstButtonReturn else { return }
        }
        Task { await ejectDrive(drive, from: id) }
    }
}

extension Library {
    /// What a running machine was started with where that is known, as the copy of its memory fits nothing else.
    private func asStarted(_ machine: Machine) -> Machine {
        guard let started = runRecord(of: machine.id) else { return machine }
        var kept = Self.keepingLaunchedHardware(started, now: machine)
        (kept.disposable, kept.throwaway, kept.template) = (machine.disposable, machine.throwaway, machine.template)
        return kept
    }

    /// Why the running machine `id` cannot be forked, as far as the app can tell, or nil. The engine has the last word.
    func whyNotForked(_ id: UUID) -> String? {
        guard let machine = machines.first(where: { $0.id == id }), running.contains(id), machine.hasControls else {
            return String(localized: "Only a running Linux or Windows machine can be forked.")
        }
        // Its memory fits only what it was started with, which the list does not have.
        if runRecord(of: id)?.safeStart == true {
            return String(localized: "It is running in a safe start. Shut it down and start it again first.")
        }
        let started = asStarted(machine)
        // The record, not `started`, which has the setting as it is now: that one is for the next start.
        if (launchRecord(of: id) ?? machine).disposable == true {
            return String(localized: "A machine that throws away its changes cannot be forked.")
        }
        if started.secondDisk != nil {
            return String(localized: """
                It has a second disk, which both machines would write to. Shut it down, detach the second disk on its \
                General tab, and start it again.
                """)
        }
        if started.advanced.options.split(separator: " ").contains("--nvram") {
            return String(localized: "Its options keep the UEFI variables elsewhere (--nvram), which a fork cannot copy.")
        }
        if let drive = drives(of: id).first(where: \.writable) {
            let name = (drive.path as NSString).lastPathComponent
            return String(localized: "It can write to the drive “\(name)”. Eject that first.")
        }
        if suspending.contains(id) { return String(localized: "The machine is being suspended.") }
        return nil
    }

    /// Make a second machine of the running one, which carries on from this moment when it is started, and list it
    /// after the first. The first runs on.
    @discardableResult
    func fork(_ id: UUID) async -> UUID? {
        guard let machine = machines.first(where: { $0.id == id }), activity[id] == nil else { return nil }
        let cannot = String(localized: "Cannot fork “\(machine.name)”")
        if let why = whyNotForked(id) {
            alert(cannot, why)
            return nil
        }
        if let why = whyNoRoomToCopy([machine.disk], into: disks) {
            alert(cannot, why)
            return nil
        }
        var twin = asStarted(machine)
        twin.id = UUID()
        (twin.template, twin.throwaway, twin.startWithApp, twin.pinned, twin.lastStarted) = (nil, nil, nil, nil, nil)
        // A fork is made only of a run that keeps its changes, and is made to be kept.
        (twin.secondDisk, twin.disposable) = (nil, nil)
        // The crashes were the first one's.
        twin.rendererCrashes = nil
        twin.use = nil
        // Ejected so that the fork could be made: a writable image is one machine's at a time.
        if let installer = twin.installer, driveRecord(of: id)?.ejected == installer { twin.installer = nil }
        // A port of the Mac leads into one machine only, and these go on leading into the first.
        if twin.developer != nil { twin.advanced.forward = "" }
        let kind = Self.copiedEnding(of: machine.disk)
        twin.disk = disks.appendingPathComponent("\(twin.id.uuidString).\(kind)").path
        try? FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)

        activity[id] = String(localized: "Forking…")
        defer { activity[id] = nil }
        // As long as `notvm ctl` waits: all of the memory is written.
        let answer = await control(machine.disk, "fork \(twin.disk)", 600_000)
        guard answer == "ok" else {
            // Nothing is taken away here: the engine does that when it fails, and without an answer it may yet succeed.
            alert(cannot, Self.driveComplaint(answer))
            return nil
        }
        // What the setup screen of the machine was told, which the engine does not know of.
        try? FileManager.default.copyItem(atPath: machine.disk + ".setup", toPath: twin.disk + ".setup")
        // Now, as another machine may have taken a name while the memory was written.
        twin.name = unusedName(String(localized: "\(machine.name) fork"))
        let after = machines.firstIndex { $0.id == id }.map { $0 + 1 } ?? machines.count
        machines.insert(twin, at: after)
        save()
        // As `launched` in Library.swift names it: the saved state fits this hardware, and it says which drives the
        // next run has.
        try? JSONEncoder().encode(twin).write(to: folder.appendingPathComponent("\(twin.id.uuidString).launched.json"))
        return twin.id
    }

    /// Say what a fork is, or why there cannot be one, and make it.
    func forkWithAlert(_ id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }), activity[id] == nil else { return }
        if let why = whyNotForked(id) {
            alert(String(localized: "Cannot fork “\(machine.name)”"), why)
            return
        }
        guard Self.forkQuestion(machine).runModal() == .alertFirstButtonReturn else { return }
        Task { await forkAnnounced(id) }
    }

    static func forkQuestion(_ machine: Machine) -> NSAlert {
        let question = NSAlert()
        question.messageText = String(localized: "Fork “\(machine.name)”?")
        var words = String(localized: """
            A new machine appears beside this one. Start it, and it carries on from this moment. This one pauses while \
            its memory is saved, then goes on.

            Both have the same names and network address, and use the same shared folder. A machine with a second \
            disk, or a drive it can write to, cannot be forked.
            """)
        if !machine.advanced.ports.isEmpty {
            words += " " + String(localized: "Forwarded ports stay with this one.")
        }
        question.informativeText = words
        question.addButton(withTitle: String(localized: "Fork"))
        question.addButton(withTitle: String(localized: "Cancel"))
        return question
    }

    /// Fork, and offer to show what was made.
    private func forkAnnounced(_ id: UUID) async {
        guard let twin = await fork(id), let made = machines.first(where: { $0.id == twin }) else { return }
        Notices.shared.post(String(localized: "Made “\(made.name)”"), symbol: "arrow.triangle.branch", action: .init(
            title: String(localized: "Show")
        ) { [weak self] in self?.page = .machine(twin) })
    }
}
