import AppKit

/// The log of a machine that stopped with an error, opened from the message that says so.
extension Library {
    /// The log the message of `problem` offers to open, if it offers one: that of its machine, or the copy kept of one
    /// that was thrown away. A message that has a crash report, earlier settings or a setting's page to offer has buttons enough.
    var offeredLog: URL? {
        guard let problemMachine, crashReport == nil, problemResume == nil, problemSetting == nil else { return nil }
        let log = problemKept?.appendingPathComponent("\(problemMachine.uuidString).log") ?? log(of: problemMachine)
        return Self.isLog(log) ? log : nil
    }

    /// Open `log` in the Mac's program for logs, or show it in the Finder when there is none that can. A thrown-away
    /// machine's log goes with `kept` once the message has been answered, so a copy of it is opened.
    func showLog(_ log: URL, kept: URL?,
                 open: (URL) -> Bool = { NSWorkspace.shared.open($0) },
                 reveal: (URL) -> Void = { NSWorkspace.shared.activateFileViewerSelecting([$0]) }) {
        // Looked at again, as time has passed since the button was drawn.
        guard Self.isLog(log) else { return }
        var shown = log
        if kept != nil {
            guard let copy = Self.privateCopy(of: log) else { return reveal(log) }
            discardKept(kept)
            shown = copy
        }
        if !open(shown) { reveal(shown) }
    }

    /// Whether there is something to read at `log`. A machine writes where its log is, so a link in its place is not
    /// taken for one.
    private static func isLog(_ log: URL) -> Bool {
        var found = stat()
        return lstat(log.path, &found) == 0 && found.st_mode & S_IFMT == S_IFREG && found.st_size > 0
    }

    /// A copy of `log` in a new temporary folder that only the user can look into.
    private static func privateCopy(of log: URL) -> URL? {
        let files = FileManager.default
        let folder = files.temporaryDirectory.appendingPathComponent("notvm-log-\(UUID().uuidString)")
        let copy = folder.appendingPathComponent(log.lastPathComponent)
        do {
            try files.createDirectory(at: folder, withIntermediateDirectories: false,
                                      attributes: [.posixPermissions: 0o700])
            try files.copyItem(at: log, to: copy)
        } catch {
            try? files.removeItem(at: folder)
            return nil
        }
        return isLog(copy) ? copy : nil
    }
}
