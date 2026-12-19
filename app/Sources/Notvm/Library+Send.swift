import Foundation

extension Library {
    /// Send files or folders of the Mac to a running machine's Downloads, as `notvm ctl <disk> send <path>` does. That
    /// needs the helper inside the machine (the person's own choice, made on the page), so nothing is sent otherwise.
    func send(_ files: [URL], to id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }), running.contains(id) else { return }
        guard machine.hasControls, machine.helper == true, machine.hasNetwork else {
            alert(String(localized: "“\(machine.name)” cannot take files yet"),
                  String(localized: "Turn on “Share the clipboard and files” on its General tab, start it and run the command shown there inside it."))
            return
        }
        let paths = Self.sendable(files)
        guard !paths.isEmpty else { return }
        Task {
            for path in paths where !(await ask("send \(path)", of: id, within: 10_000)) { return }
        }
    }

    /// The paths of `files` that can go over the control socket: files on the Mac, by their whole path, whose name does
    /// not hold a line break, which would end the request early and begin another.
    nonisolated static func sendable(_ files: [URL]) -> [String] {
        files.filter(\.isFileURL).map(\.path).filter { $0.hasPrefix("/") && !$0.contains("\n") && !$0.contains("\r") }
    }
}
