import AppKit
import Foundation

extension Library {
    /// Whether files may go into a running machine on a USB stick, which needs nothing inside it. Not yet tried in a
    /// real guest: false turns the path off, and only the helper takes files then.
    nonisolated static let sticksForFiles = true
    /// What `notvm` calls every stick it makes of files (`stick.rs`).
    nonisolated static let stickName = "NOTVM"
    /// The longest request a machine reads (`LONGEST` in `control.rs`).
    nonisolated static let longestRequest = 64 << 10

    /// Send files or folders of the Mac into a running machine, however it can take them.
    func send(_ files: [URL], to id: UUID) {
        Task {
            await deliver(files, to: id) { disk, request, wait in
                await Task.detached { Control.ask(disk, request, within: wait) }.value
            }
        }
    }

    /// Choose files on the Mac to send into a running machine: what dropping them does, for the keyboard.
    func chooseFilesToSend(to id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }), machine.hasControls, running.contains(id) else { return }
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.message = String(localized: "Choose what to send to “\(machine.name)”.")
        panel.prompt = String(localized: "Send")
        guard panel.runModal() == .OK else { return }
        send(panel.urls, to: id)
    }

    /// Put `files` into the machine: in its Downloads when the helper inside it is answering, and otherwise on a USB
    /// stick. `ask` puts one request to the machine's control socket.
    func deliver(_ files: [URL], to id: UUID, sticks: Bool = Library.sticksForFiles,
                 ask: @escaping (String, String, Int32) async -> String?) async {
        // A link dragged from a browser is no file, and there is nothing to say of its name.
        let files = files.filter(\.isFileURL)
        guard !files.isEmpty, let machine = machines.first(where: { $0.id == id }), running.contains(id) else { return }
        let name = machine.name
        let cannot = String(localized: "“\(name)” cannot take files")
        guard machine.hasControls else {
            alert(cannot, String(localized: "notvm cannot send files into a macOS machine."))
            return
        }
        guard statuses[id]?.paused != true, !suspending.contains(id) else {
            alert(cannot, String(localized: "Resume the machine, then send the files again."))
            return
        }
        var paths = Self.sendable(files)
        guard !paths.isEmpty else {
            alert(cannot, String(localized: "A name with a line break in it cannot be sent. Rename the file."))
            return
        }
        let disk = machine.disk
        let silent = String(localized: "It is not responding. Try again, or use Force Stop.")
        guard let helper = await ask(disk, "helper", 2000) else {
            alert(cannot, silent)
            return
        }
        let answering = helper == "helper answering"
        // Without a stick to fall back on, a helper that is only slow still gets the files, and keeps them until then.
        let stickable = sticks && machine.hasUSB
        if answering || (!stickable && helper == "helper quiet") {
            for (sent, path) in paths.enumerated() {
                let answer = await ask(disk, "send \(path)", 10_000)
                guard answer == "ok" else {
                    let why = answer.map(Self.sentence) ?? silent
                    alert(cannot, sent == 0 ? why
                        : why + " " + String(localized: "Sent before that: \(sent) of \(paths.count)."))
                    return
                }
            }
            if answering {
                Notices.shared.post(Self.sentNotice(paths), symbol: "arrow.down.doc")
            } else {
                Notices.shared.post(String(localized: "Waiting for the helper script in “\(name)” to run."),
                                    symbol: "clock", lasting: Notices.withAction)
            }
            leftOut(files.count - paths.count)
            return
        }
        guard stickable else {
            alert(cannot, String(localized:
                "Turn on “Share the clipboard and files” on its General tab, start it and run the command shown there inside it."))
            return
        }
        // The paths of a stick's request are apart by tabs, so a name that holds one cannot be among them.
        paths.removeAll { $0.contains("\t") }
        guard !paths.isEmpty else {
            alert(cannot, String(localized: "A name with a tab in it cannot go on a USB stick. Rename the file."))
            return
        }
        let request = "usb-stick ro " + paths.joined(separator: "\t")
        guard request.utf8.count < Self.longestRequest else {
            alert(cannot, String(localized: "That is too many files at once. Put them in a folder and send the folder."))
            return
        }
        let note = String(localized: "Making a USB stick for “\(name)”…")
        beginWorking(note)
        // As long as `notvm ctl` waits: a large folder takes a while to copy into the stick.
        let answer = await ask(disk, request, 3_600_000)
        finished(note)
        guard answer == "ok" else {
            alert(cannot, answer.map(Self.sentence) ?? silent)
            return
        }
        Notices.shared.post(Self.stickNotice(paths), symbol: "externaldrive", action: .init(
            title: String(localized: "Eject")) { [weak self] in
                Task {
                    let answer = await ask(disk, "usb-stick eject", 10_000)
                    // A machine that has stopped since took its stick with it.
                    guard answer != "ok", self?.running.contains(id) == true else { return }
                    self?.alert(String(localized: "“\(name)” could not do that"), answer.map(Self.sentence) ?? silent)
                }
            })
        leftOut(files.count - paths.count)
    }

    private func leftOut(_ count: Int) {
        guard count > 0 else { return }
        Notices.shared.post(String(localized: "Left out, for a name that cannot be sent: \(count)."),
                            symbol: "exclamationmark.triangle", lasting: Notices.withAction)
    }

    nonisolated private static func holdsFolder(_ paths: [String]) -> Bool {
        paths.contains { path in
            var folder: ObjCBool = false
            return FileManager.default.fileExists(atPath: path, isDirectory: &folder) && folder.boolValue
        }
    }

    /// What is said when the helper has been given `paths`.
    nonisolated static func sentNotice(_ paths: [String]) -> String {
        if paths.count == 1 {
            return String(localized: "Sent “\((paths[0] as NSString).lastPathComponent)” to Downloads")
        }
        return holdsFolder(paths) ? String(localized: "Sent \(paths.count) items to Downloads")
            : String(localized: "Sent \(paths.count) files to Downloads")
    }

    /// What is said when `paths` are on a stick that is plugged into the machine.
    nonisolated static func stickNotice(_ paths: [String]) -> String {
        if paths.count == 1 {
            let file = (paths[0] as NSString).lastPathComponent
            return String(localized: "Put “\(file)” on a USB stick named \(stickName) in the machine")
        }
        return holdsFolder(paths)
            ? String(localized: "Put \(paths.count) items on a USB stick named \(stickName) in the machine")
            : String(localized: "Put \(paths.count) files on a USB stick named \(stickName) in the machine")
    }

    /// Whether dropping `files` on a running machine's page could also mean making a machine of them: one image of a
    /// system, on its own.
    nonisolated static func mayBeForNewMachine(_ files: [URL]) -> Bool {
        guard files.count == 1, let file = files.first, !file.hasDirectoryPath else { return false }
        return ["iso", "ipsw", "img"].contains(file.pathExtension.lowercased())
    }

    /// The paths of `files` that can go over the control socket: files on the Mac, by their whole path, whose name does
    /// not hold a line break, which would end the request early and begin another.
    nonisolated static func sendable(_ files: [URL]) -> [String] {
        files.filter(\.isFileURL).map(\.path).filter { $0.hasPrefix("/") && !$0.contains("\n") && !$0.contains("\r") }
    }
}
