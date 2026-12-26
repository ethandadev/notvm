import Foundation

/// Making disks, the second disk, and making a disk bigger.
extension Library {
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
    static func isPacked(_ disk: URL) -> Bool {
        guard let file = try? FileHandle(forReadingFrom: disk) else { return false }
        defer { try? file.close() }
        let head = (try? file.read(upToCount: 32)) ?? Data()
        return ["QFI\u{FB}", "KDMV", "# Disk DescriptorFile", "COWD", "conectix", "vhdxfile"].contains { magic in
            head.starts(with: magic.unicodeScalars.map { UInt8($0.value) })
        }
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

    /// The other machines that have `machine`'s second disk, as their disk or their second one.
    func alsoUsingSecondDisk(of machine: Machine) -> [Machine] {
        guard let second = machine.secondDisk else { return [] }
        let path = Self.standardized(second)
        return machines.filter { other in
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
}
