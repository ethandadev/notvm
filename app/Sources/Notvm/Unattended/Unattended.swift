import Foundation

/// An installation that runs by itself: the drive with its answers is made beside the list of machines before the
/// machine first starts, and is deleted as soon as that run is over, however it ended.
enum Unattended {
    /// The drives made by this run of the app for machines that have not yet started, which are not to be swept away.
    @MainActor static var prepared: Set<UUID> = []

    static func drive(of id: UUID, in folder: URL) -> URL {
        folder.appendingPathComponent("\(id.uuidString).answers.img")
    }

    /// `arguments` with the answer drive plugged in before the installer, so that its boot loader is found first.
    static func adding(_ drive: URL?, to arguments: [String]) -> [String] {
        guard let drive, let at = arguments.firstIndex(of: "--usb-image") else { return arguments }
        var arguments = arguments
        arguments.insert(contentsOf: ["--usb-image", drive.path], at: at)
        return arguments
    }

    /// Whether the installer said on the drive that it reached its end.
    static func finished(_ drive: URL) -> Bool {
        said(on: drive).starts(with: DebianAnswers.done)
    }

    /// Why the installation was given up, if the watcher beside the installer said so on the drive.
    static func trouble(_ drive: URL) -> DebianAnswers.Trouble? {
        let words = said(on: drive).split(whereSeparator: { !$0.isLetter && $0 != "-" })
        guard words.first == Substring(DebianAnswers.failed), words.count > 1 else { return nil }
        return DebianAnswers.Trouble(rawValue: String(words[1]))
    }

    private static func said(on drive: URL) -> String {
        guard let file = try? FileHandle(forReadingFrom: drive) else { return "" }
        defer { try? file.close() }
        guard (try? file.seek(toOffset: UInt64(DebianAnswers.doneSector * 512))) != nil,
              let sector = try? file.read(upToCount: 512) else { return "" }
        return String(decoding: sector.prefix { $0 != 0 }, as: UTF8.self)
    }

    /// What the person is told of an installation of `name` that was given up.
    static func words(of trouble: DebianAnswers.Trouble, for name: String) -> String {
        switch trouble {
        case .network:
            String(localized: """
                “\(name)” was not set up: the installer could not download from Debian. Check the Mac’s internet \
                connection, then delete this machine and set up a new one.
                """)
        case .disk:
            String(localized: """
                “\(name)” was not set up: its disk is too small for the system. Delete this machine and set up one with \
                a larger disk.
                """)
        case .question:
            String(localized: """
                “\(name)” was not set up: the installer stopped at a question. Delete this machine and set up a new one, \
                or start it and answer the installer’s questions yourself.
                """)
        }
    }

    enum Failure: LocalizedError {
        case notAnInstaller

        var errorDescription: String? {
            String(localized: "This image is not one notvm can set up by itself.")
        }
    }

    /// What the image holds that the drive is made with: the name of the file that tells it apart, and its own boot
    /// loader. Read with macOS's `bsdtar`, which mounts nothing.
    static func parts(of image: URL) throws -> (media: String, shim: Data, grub: Data) {
        func read(_ arguments: [String]) throws -> Data {
            let process = Process()
            let pipe = Pipe()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/bsdtar")
            process.arguments = arguments
            process.standardOutput = pipe
            process.standardError = FileHandle.nullDevice
            try process.run()
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            guard process.terminationStatus == 0, !data.isEmpty else { throw Failure.notAnInstaller }
            return data
        }
        let listed = String(decoding: try read(["-tf", image.path, ".disk/id/*"]), as: UTF8.self)
        guard let media = listed.split(separator: "\n").map({ $0.dropFirst(".disk/id/".count) })
            .first(where: { $0.wholeMatch(of: #/[0-9a-f-]+/#) != nil }) else { throw Failure.notAnInstaller }
        return (String(media), try read(["-xOf", image.path, "EFI/boot/bootaa64.efi"]),
                try read(["-xOf", image.path, "EFI/boot/grubaa64.efi"]))
    }

    /// Make the drive for `answers`, readable by nobody else and in no backup: both before anything is in it.
    static func write(_ answers: DebianAnswers, installing image: URL, to drive: URL) throws {
        let parts = try parts(of: image)
        let content = answers.drive(media: parts.media, shim: parts.shim, grub: parts.grub)
        try? FileManager.default.removeItem(at: drive)
        guard FileManager.default.createFile(atPath: drive.path, contents: nil, attributes: [.posixPermissions: 0o600])
        else { throw CocoaError(.fileWriteUnknown, userInfo: [NSFilePathErrorKey: drive.path]) }
        do {
            var left = URLResourceValues()
            left.isExcludedFromBackup = true
            var made = drive
            try made.setResourceValues(left)
            // Into the file that is there: one put in its place would be in the backups again.
            let file = try FileHandle(forWritingTo: drive)
            defer { try? file.close() }
            try file.write(contentsOf: content)
        } catch {
            try? FileManager.default.removeItem(at: drive)
            throw error
        }
    }
}

extension Installer {
    /// Offered only for one seen to install itself from the click to its login screen, untouched.
    var installsItself: Bool { name.hasPrefix("Debian") }
}

extension Library {
    /// The answer drive of a machine, while there is one.
    func answerDrive(of id: UUID) -> URL? {
        let drive = Unattended.drive(of: id, in: folder)
        return FileManager.default.fileExists(atPath: drive.path) ? drive : nil
    }

    /// Make the drive for a machine that is about to start for the first time.
    func prepare(_ answers: DebianAnswers, for machine: Machine, installing image: URL) throws {
        try Unattended.write(answers, installing: image, to: Unattended.drive(of: machine.id, in: folder))
        Unattended.prepared.insert(machine.id)
    }

    /// Delete the answer drive of a machine whose run is over, and, if the installer reached its end, take the installer
    /// out and start the machine from its disk. A machine that was suspended keeps it: it wakes with it plugged in.
    /// False if there was nothing to do.
    @discardableResult
    func finishInstall(_ id: UUID) -> Bool {
        guard let drive = answerDrive(of: id) else { return false }
        let machine = machines.first { $0.id == id }
        if let machine, machine.disposable != true,
           FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk)) { return false }
        let done = Unattended.finished(drive)
        let trouble = Unattended.trouble(drive)
        do {
            try FileManager.default.removeItem(at: drive)
        } catch {
            problem = String(localized: """
                The file with the installer’s answers could not be deleted: \(error.localizedDescription) It is at \
                \(drive.path).
                """)
            return false
        }
        Unattended.prepared.remove(id)
        guard var machine else { return true }
        if let trouble {
            // A question of its own, which stays until it is read.
            problem = Unattended.words(of: trouble, for: machine.name)
            return true
        }
        guard done, let index = machines.firstIndex(where: { $0.id == id }) else {
            Notices.shared.post(String(localized: """
                “\(machine.name)” was not set up to the end. Starting it again opens the installer, where you answer its \
                questions.
                """), symbol: "exclamationmark.triangle")
            return true
        }
        machine.installer = nil
        machines[index] = machine
        save()
        Checklist.record(id)
        Notices.shared.post(String(localized: "“\(machine.name)” is installed. It is starting."))
        start(machine)
        return true
    }

    /// Delete the drives that no run is going to delete: left by an app that was closed while installing, or of a
    /// machine that has been removed.
    func sweepAnswers() {
        let files = (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []
        for file in files where file.hasSuffix(".answers.img") {
            guard let id = UUID(uuidString: String(file.dropLast(".answers.img".count))), processes[id] == nil else {
                continue
            }
            if let machine = machines.first(where: { $0.id == id }),
               Unattended.prepared.contains(id) || running.contains(id) || Self.inUse(machine.disk) {
                continue
            }
            finishInstall(id)
        }
    }
}
