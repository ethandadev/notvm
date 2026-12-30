import Foundation

/// What is asked before an image's other files are read: `all` is the whole list, where `text` cannot hold it.
struct FollowQuestion: Equatable {
    let title: String, text: String
    let all: String?
}

/// Taking in a disk that was made elsewhere, and a machine as one file, out and in.
extension Library {
    nonisolated static let diskEndings = ["img", "raw", "ndisk", "nenc"]

    /// The ending `disk` has, in small letters, as another would have an encrypted disk taken for a raw one.
    nonisolated static func ending(of disk: String) -> String {
        let named = (disk as NSString).pathExtension.lowercased()
        return diskEndings.contains(named) ? named : "img"
    }

    /// The ending of a copy of `disk`: the kind of a disk is told by its name.
    nonisolated static func copiedEnding(of disk: String) -> String {
        let ending = (disk as NSString).pathExtension.lowercased()
        return ["ndisk", "nenc"].contains(ending) ? ending : "img"
    }

    /// Whether the file is a qcow2, VMDK, VDI, VHD or VHDX disk, which a machine gets a copy of: by its name, or by
    /// what it holds when it is called a raw one (cloud images that are qcow2 are often .img).
    nonisolated static func isForeign(_ disk: URL) -> Bool {
        let ending = disk.pathExtension.lowercased()
        if ["qcow2", "qcow", "vmdk", "vhd", "vhdx", "vdi"].contains(ending) { return true }
        guard ["img", "raw"].contains(ending) else { return false }
        return holds(["QFI\u{FB}", "KDMV", "conectix", "vhdxfile"], disk) || isUnrunFixedVHD(disk)
    }

    /// Whether the file is a fixed VHD, whatever it is called: it ends in a VHD's footer, sound by its mark and its
    /// sum, of a fixed disk as long as all that comes before it. Such a disk begins with its first sector, so this is all
    /// that tells it from a raw one.
    nonisolated static func endsAsFixedVHD(_ disk: URL) -> Bool {
        var found = stat()
        // Only a file: a pipe would be waited on for ever.
        guard stat(disk.path, &found) == 0, found.st_mode & S_IFMT == S_IFREG, found.st_size >= 512,
              let file = try? FileHandle(forReadingFrom: disk) else { return false }
        defer { try? file.close() }
        let end = UInt64(found.st_size - 512)
        guard (try? file.seek(toOffset: end)) != nil, let footer = try? file.read(upToCount: 512), footer.count == 512,
              footer.starts(with: Array("conectix".utf8)) else { return false }
        let bytes = [UInt8](footer)
        let number = { (field: Range<Int>) in bytes[field].reduce(UInt64(0)) { $0 << 8 | UInt64($1) } }
        let sum = bytes.enumerated().reduce(UInt32(0)) { (64..<68).contains($1.offset) ? $0 : $0 + UInt32($1.element) }
        return number(64..<68) == UInt64(~sum) && number(60..<64) == 2 && number(48..<56) == end
    }

    /// Whether the file begins as one of `magics` does, or as a VDI, whose sign comes after 64 bytes of words.
    nonisolated static func holds(_ magics: [String], _ disk: URL) -> Bool {
        guard let file = try? FileHandle(forReadingFrom: disk) else { return false }
        defer { try? file.close() }
        let head = (try? file.read(upToCount: 68)) ?? Data()
        return head.dropFirst(64).elementsEqual([0x7f, 0x10, 0xda, 0xbe]) || magics.contains { magic in
            head.starts(with: magic.unicodeScalars.map { UInt8($0.value) })
        }
    }

    /// What is said when `image` could not be copied: the file's name, then why.
    nonisolated static func importFailure(_ why: String, _ image: URL) -> String {
        let name = image.lastPathComponent
        if why.localizedCaseInsensitiveContains("not enough room") || why.contains("No space left") {
            return String(localized: "Could not copy “\(name)”: there is not enough free space for it on this Mac.")
        }
        let path = image.path + ": "
        let reason = why.hasPrefix(path) ? sentence(String(why.dropFirst(path.count))) : why
        return String(localized: "Could not copy “\(name)”. \(reason)")
    }

    /// Copy the disk in `image` to `place` with `notvm img import`, once the person has agreed to the other files that
    /// the image names itself: what it sits on, its parts. None is followed for a disk that a machine lists or the
    /// library keeps, as what is in one was written by its machine. False, too, if the person did not agree.
    func imported(_ image: URL, to place: URL, quietly: ((String) -> Void)? = nil) async -> Bool {
        let copy = ["img", "import", image.path, place.path]
        if isKept(image) {
            return await tool(["img", "import", "--alone"] + copy.dropFirst(2), quietly: quietly) != nil
        }
        guard let said = await tool(["img", "needs", image.path], quietly: quietly) else { return false }
        // A NUL ends each name, as a name may hold anything else.
        let others = said.split(separator: "\0").map(String.init)
        if !others.isEmpty {
            if let kept = others.first(where: { isKept(URL(fileURLWithPath: $0)) }) {
                problem = String(localized: """
                    “\(Self.shown(image.lastPathComponent))” names a machine’s disk, \
                    “\(Self.shown((kept as NSString).lastPathComponent))”. It was not copied.
                    """)
                return false
            }
            guard confirmFollow(Self.followQuestion(image, others)) else { return false }
        }
        return await tool(copy, quietly: quietly) != nil
    }

    /// A name from a file as it is shown: what would turn the text around, break its line or not be seen is written out.
    nonisolated static func shown(_ name: String) -> String {
        name.unicodeScalars.reduce(into: "") { out, scalar in
            switch scalar.properties.generalCategory {
            case .control, .format, .lineSeparator, .paragraphSeparator:
                out += "\\u{\(String(scalar.value, radix: 16, uppercase: true))}"
            default: out.unicodeScalars.append(scalar)
            }
        }
    }

    /// The question before the other files `image` names are read. Every one is in it, by where it is from the image's
    /// folder.
    nonisolated static func followQuestion(_ image: URL, _ others: [String]) -> FollowQuestion {
        let folder = image.deletingLastPathComponent().path + "/"
        let names = others.map { shown($0.hasPrefix(folder) ? String($0.dropFirst(folder.count)) : $0) }
        let name = shown(image.lastPathComponent)
        if names.count == 1 {
            return FollowQuestion(title: String(localized: "“\(name)” needs “\(names[0])”. Use both?"), text: "", all: nil)
        }
        let few = 8
        return FollowQuestion(
            title: String(localized: "“\(name)” needs \(names.count) other files. Use them all?"),
            text: names.prefix(few).joined(separator: "\n") + (names.count > few ? "\n…" : ""),
            all: names.count > few ? names.joined(separator: "\n") : nil)
    }

    /// Whether `file` is a machine's disk, or lies in the folder the library keeps disks in. Told by what the file is,
    /// as one file has many names.
    func isKept(_ file: URL) -> Bool {
        func identity(_ url: URL) -> [UInt64]? {
            var found = stat()
            guard stat(url.path, &found) == 0 else { return nil }
            return [UInt64(truncatingIfNeeded: found.st_dev), UInt64(found.st_ino)]
        }
        guard let found = identity(file) else { return false }
        let listed = machines.flatMap { [$0.disk, $0.secondDisk].compactMap { $0 } }
        if listed.contains(where: { identity(URL(fileURLWithPath: $0)) == found }) { return true }
        guard let own = identity(disks) else { return false }
        var folder = file.resolvingSymlinksInPath()
        while folder.path != "/", !folder.path.isEmpty {
            folder.deleteLastPathComponent()
            if identity(folder) == own { return true }
        }
        return false
    }

    /// Whether it is a fixed VHD that no machine has run from, which is then not taken for a raw disk. One with what a
    /// run leaves beside it goes on as it did in 1.5.0 and before.
    nonisolated static func isUnrunFixedVHD(_ disk: URL) -> Bool {
        endsAsFixedVHD(disk)
            && !["nvram", "tpm", "suspend", "snapshots"].contains { FileManager.default.fileExists(atPath: disk.path + "." + $0) }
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
        let failure = { (why: String) in self.problem = Self.importFailure(why, image) }
        guard await imported(image, to: disk, quietly: failure) else {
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

    /// The name of the settings inside an exported machine.
    nonisolated static let exportedSettings = "notvm-machine.json"

    /// The second disk an export of `machine` takes with it: one the library keeps, as a file of its own, whose name
    /// is free in the archive. One from elsewhere could be any size and on any drive.
    func exportedSecondDisk(of machine: Machine) -> URL? {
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
    func exportWarnings(for machine: Machine, savedState: Bool = true) -> [String] {
        var warnings: [String] = []
        if savedState && isSuspended(machine) {
            warnings.append(String(localized:
                "The saved state is not included. The machine will start as if its power had been cut."))
        }
        if let second = machine.secondDisk, exportedSecondDisk(of: machine) == nil {
            let path = (second as NSString).abbreviatingWithTildeInPath
            warnings.append(String(localized: "The second disk at \(path) is not included."))
        }
        if let snapshots = try? FileManager.default.contentsOfDirectory(atPath: machine.disk + ".snapshots"),
           !snapshots.isEmpty {
            warnings.append(String(localized: "Snapshots are not included."))
        }
        if let share = machine.share {
            let path = (share as NSString).abbreviatingWithTildeInPath
            warnings.append(String(localized: "The shared folder \(path) is not shared by the copy."))
        }
        if machine.system != .macos, machine.reach == .machines, machine.offline != true {
            warnings.append(String(localized:
                "This machine is on the private network. The copy starts offline, until Offline is turned off for it."))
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
        // An export is written out whole, on any file system: empty parts of a disk stay out of it, the rest does not.
        let parts = [disk, second].compactMap { $0 }.flatMap { part in CopyRoom.beside.map { part.path + $0 } }
        if let why = CopyRoom.refusal(
            needed: CopyRoom.bytes(parts, held: true), on: volume(of: file.deletingLastPathComponent())) {
            problem = why
            return false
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
        // The picture and then the settings, at the front, where a preview is read from without unpacking the disks.
        var arguments = ["-c", "-L", "-f", made.path, "-C", staging.path]
            + exportedPicture(of: machine, in: staging) + ["./" + Self.exportedSettings]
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
    nonisolated static let exportedBeside = [".nvram", ".tpm", ".identity", ".setup", ".fingerprint"] + macFiles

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
        return await adopt(staging: staging, from: file.lastPathComponent)
    }

    /// The machine of what is in `staging`, laid out as an export unpacks, with its files moved among the app's disks.
    /// `source` names where it came from, for what is said when it is refused.
    func adopt(staging: URL, from source: String) async -> UUID? {
        let refused = String(localized: "\(source) is not a machine exported by notvm.")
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
            // Not asked of a fixed VHD: a machine that runs from one comes over as it did before.
            guard !Self.isForeign(second) && !Self.isPacked(second) || Self.endsAsFixedVHD(second) else {
                problem = refused
                return nil
            }
        }
        // A disk on top of another image would have the machine read whatever file of this Mac's it names.
        for name in parts where decoded.system != .macos && (name as NSString).pathExtension.lowercased() == "ndisk" {
            guard let info = await tool(["img", "info", staging.appendingPathComponent(name).path]) else { return nil }
            guard !info.contains("on top of") else {
                problem = String(localized: "\(source) holds a disk on top of another image, which notvm does not open.")
                return nil
            }
        }
        var machine = decoded.imported()
        machine.id = UUID()
        machine.name = unusedName(machine.name)
        let disk = disks.appendingPathComponent(machine.id.uuidString).appendingPathExtension(Self.ending(of: decoded.disk))
        var moves = [(decoded.disk, disk)]
        if let second = decoded.secondDisk {
            let kept = freeDataDisk(for: machine.name, ending: Self.ending(of: second))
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
}
