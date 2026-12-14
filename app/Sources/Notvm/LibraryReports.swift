import Foundation

/// Why a report could not be made, as the sheet says it.
struct ReportFailure: LocalizedError {
    let errorDescription: String?

    init(_ said: String) {
        errorDescription = said
    }
}

/// What the app keeps to find a fault with (each machine's log and the one before it, and what is left of a thrown-away
/// machine that failed), and the reports `notvm report` makes of it.
extension Library {
    /// The log a machine writes now, or that of its last run.
    func log(of id: UUID) -> URL { logFile("\(id.uuidString).log") }

    /// The log of the run before that one.
    func previousLog(of id: UUID) -> URL { logFile("\(id.uuidString).previous.log") }

    /// Where logs go, unless there is only one where they used to be, in the library.
    private func logFile(_ name: String) -> URL {
        let new = machineLogs.appendingPathComponent(name)
        let old = folder.appendingPathComponent(name)
        let files = FileManager.default
        return files.fileExists(atPath: new.path) || !files.fileExists(atPath: old.path) ? new : old
    }

    /// Every file a machine's logs can be in.
    func logFiles(of id: UUID) -> [URL] {
        [machineLogs, folder].flatMap { place in
            [".log", ".previous.log"].map { place.appendingPathComponent(id.uuidString + $0) }
        }
    }

    /// A new, empty log for a machine about to start, which only the user can read. The one before it is kept.
    func openLog(of id: UUID) -> FileHandle? {
        let files = FileManager.default
        try? Support.makePrivateFolder(machineLogs)
        let new = machineLogs.appendingPathComponent("\(id.uuidString).log")
        let last = log(of: id)
        // An empty one, left by a start that failed, does not take the place of the one before.
        if let size = try? files.attributesOfItem(atPath: last.path)[.size] as? Int, size > 0 {
            let previous = machineLogs.appendingPathComponent("\(id.uuidString).previous.log")
            try? files.removeItem(at: previous)
            try? files.moveItem(at: last, to: previous)
            try? files.setAttributes([.posixPermissions: 0o600], ofItemAtPath: previous.path)
        }
        // Nothing is left where logs used to be.
        try? files.removeItem(at: folder.appendingPathComponent("\(id.uuidString).log"))
        try? files.removeItem(at: new)
        guard files.createFile(atPath: new.path, contents: nil, attributes: [.posixPermissions: 0o600]) else {
            return nil
        }
        return try? FileHandle(forWritingTo: new)
    }

    /// Turn a running machine's debug log on or off, as its settings and the app's now say, without a restart.
    func applyDebugLog(_ machine: Machine) {
        guard running.contains(machine.id) else { return }
        let verbose = machine.advanced.debugLog == true || UserDefaults.standard.bool(forKey: Settings.debugLog)
        let disk = machine.disk
        // Away from the main thread, as one that has hung answers late.
        Task.detached { _ = Control.ask(disk, verbose ? "log debug" : "log normal", within: 2000) }
    }

    /// What a report needs of a machine that is about to be deleted with all of it, copied to a folder laid out as a
    /// library, for `notvm report` to read. Nil if it could not be.
    func keepForReport(_ machine: Machine) -> URL? {
        let files = FileManager.default
        let kept = files.temporaryDirectory.appendingPathComponent("notvm-kept-\(UUID().uuidString)")
        do {
            try files.createDirectory(at: kept, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
            // The other machines too, so that their names are taken out of the report.
            let list = [machine] + machines.filter { $0.id != machine.id }
            try JSONEncoder().encode(list).write(to: kept.appendingPathComponent("machines.json"))
        } catch {
            try? files.removeItem(at: kept)
            return nil
        }
        let id = machine.id.uuidString
        let copies = [
            (log(of: machine.id), "\(id).log"), (previousLog(of: machine.id), "\(id).previous.log"),
            (folder.appendingPathComponent("\(id).profile"), "\(id).profile"),
            (folder.appendingPathComponent("\(id).png"), "\(id).png"),
        ]
        // Whichever of them there are.
        for (from, name) in copies { try? files.copyItem(at: from, to: kept.appendingPathComponent(name)) }
        return kept
    }

    /// Delete what `keepForReport` made.
    func discardKept(_ kept: URL?) {
        if let kept { try? FileManager.default.removeItem(at: kept) }
    }

    /// Run `notvm report`, with `kept` as its library for a machine that was thrown away. What goes wrong is thrown, for
    /// the sheet to say, rather than shown as the app's problem. `program` is notvm itself, but for tests.
    func makeReport(
        _ options: ReportOptions, to out: URL, kept: URL? = nil, issueURL: Bool, program: URL? = nil
    ) async throws -> MadeReport {
        let program = program ?? binary
        var environment = ProcessInfo.processInfo.environment
        if let kept { environment["NOTVM_LIBRARY"] = kept.path }
        guard let (status, printed, said) = await Self.execute(
            program, options.arguments(out: out, issueURL: issueURL), environment: environment,
            input: options.description.isEmpty ? nil : Data(options.description.utf8))
        else {
            // As the app says it elsewhere: only someone with a checkout can build it.
            throw ReportFailure(fromCheckout
                ? String(localized: "Could not run \(program.path). Build notvm first (see the README).")
                : String(localized: "Part of notvm is missing. Download notvm again."))
        }
        guard status == 0, let made = MadeReport.parse(printed) else {
            let why = said.trimmingCharacters(in: .whitespacesAndNewlines)
                .replacingOccurrences(of: "notvm: ", with: "", options: .anchored)
            throw ReportFailure(why.isEmpty ? String(localized: "The report could not be made.")
                : why.prefix(1).uppercased() + why.dropFirst())
        }
        return made
    }

    /// Make a report as the file the user chose, which the save panel may have agreed to replace. It is made apart, as
    /// `notvm report` writes over nothing, and takes the file's place only once it is whole: one that fails or is given
    /// up on leaves what was there. False if it was given up on.
    func saveReport(_ options: ReportOptions, as file: URL, kept: URL? = nil, program: URL? = nil) async throws -> Bool {
        let files = FileManager.default
        var folder: ObjCBool = false
        if files.fileExists(atPath: file.path, isDirectory: &folder), folder.boolValue {
            throw ReportFailure(String(localized: "\(file.path) is a folder."))
        }
        // On the file's own volume, to be moved into its place in one step.
        let apart = try files.url(
            for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: file.deletingLastPathComponent(),
            create: true)
        defer { try? files.removeItem(at: apart) }
        let new = apart.appendingPathComponent("report.zip")
        _ = try await makeReport(options, to: new, kept: kept, issueURL: false, program: program)
        if Task.isCancelled { return false }
        if files.fileExists(atPath: file.path) {
            _ = try files.replaceItemAt(file, withItemAt: new)
        } else {
            try files.moveItem(at: new, to: file)
        }
        // Not those of a file it replaced.
        try? files.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        return true
    }

    /// A report's folder as one file to attach, holding only what is in the folder now: what was taken out of it stays
    /// out. An older one is replaced.
    nonisolated static func zip(report folder: URL) async throws -> URL {
        let zip = URL(fileURLWithPath: folder.path + ".zip")
        try? FileManager.default.removeItem(at: zip)
        // What Finder writes in a folder it showed names what was once in it.
        for name in (try? FileManager.default.subpathsOfDirectory(atPath: folder.path)) ?? []
        where URL(fileURLWithPath: name).lastPathComponent == ".DS_Store" {
            try? FileManager.default.removeItem(at: folder.appendingPathComponent(name))
        }
        // As `notvm report` zips one.
        let flags = ["-c", "-k", "--norsrc", "--noextattr", "--noqtn", "--noacl", "--keepParent"]
        let done = await execute(URL(fileURLWithPath: "/usr/bin/ditto"), flags + [folder.path, zip.path])
        guard done?.status == 0 else {
            throw ReportFailure(String(localized: "The report could not be zipped."))
        }
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: zip.path)
        return zip
    }

    /// Run `program` to its end, away from the main thread, with `input` for it to read. Nil if it cannot be run.
    nonisolated static func execute(
        _ program: URL, _ arguments: [String], environment: [String: String]? = nil, input: Data? = nil
    ) async -> (status: Int32, out: String, err: String)? {
        // A thread of its own: what follows blocks until other work is done, and the threads that tasks share are few.
        // With all of them blocked, that work never starts.
        await withCheckedContinuation { done in
            Thread.detachNewThread { done.resume(returning: wait(for: program, arguments, environment, input)) }
        }
    }

    private nonisolated static func wait(
        for program: URL, _ arguments: [String], _ environment: [String: String]?, _ input: Data?
    ) -> (status: Int32, out: String, err: String)? {
        let process = Process()
        let output = Pipe(), errors = Pipe(), feed = Pipe()
        process.executableURL = program
        process.arguments = arguments
        if let environment { process.environment = environment }
        if input != nil { process.standardInput = feed }
        process.standardOutput = output
        process.standardError = errors
        guard (try? process.run()) != nil else { return nil }
        if let input {
            // One that ends without reading it must not take the app with it.
            _ = fcntl(feed.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1)
            Thread.detachNewThread {
                try? feed.fileHandleForWriting.write(contentsOf: input)
                try? feed.fileHandleForWriting.close()
            }
        }
        // Both as they come: a program stops for good once a pipe that nothing reads is full.
        nonisolated(unsafe) var err = Data()
        let reading = DispatchSemaphore(value: 0)
        Thread.detachNewThread {
            err = errors.fileHandleForReading.readDataToEndOfFile()
            reading.signal()
        }
        let out = output.fileHandleForReading.readDataToEndOfFile()
        reading.wait()
        process.waitUntilExit()
        return (process.terminationStatus, String(decoding: out, as: UTF8.self), String(decoding: err, as: UTF8.self))
    }
}
