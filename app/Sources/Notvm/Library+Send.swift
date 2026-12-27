import AppKit
import Foundation

extension Library {
    /// Whether files may go into a running machine on a USB stick, which needs nothing inside it: false turns the path
    /// off, and only the helper takes files then.
    nonisolated static let sticksForFiles = true
    /// What `notvm` calls every stick it makes of files (`stick.rs`).
    nonisolated static let stickName = "NOTVM"
    /// The longest request a machine reads (`LONGEST` in `control.rs`).
    nonisolated static let longestRequest = 64 << 10

    /// Send files or folders of the Mac into a running machine, however it can take them.
    func send(_ files: [URL], to id: UUID) {
        Task { await deliver(files, to: id, ask: control) }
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
                    let why = answer.map { Self.complaint($0) } ?? silent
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
        // As `make` in `stick.rs` says it, when every port is taken.
        if answer == "no USB port is free" {
            alert(cannot, String(localized:
                "There is no room for another USB stick. Eject the ones in the machine first. Ejecting inside the machine is not enough."))
            sticksMayBeIn.insert(id)
            problemEject = id
            return
        }
        guard answer == "ok" else {
            alert(cannot, answer.map { Self.complaint($0) } ?? silent)
            return
        }
        sticksMayBeIn.insert(id)
        let notice = Notices.shared.post(
            Self.stickNotice(paths, system: machine.system), symbol: "externaldrive",
            action: .init(title: String(localized: "Eject USB Sticks")) { [weak self] in
                Task { await self?.ejectSticks(id, ask: ask) }
            })
        stickNotices[id, default: []].append(notice)
        leftOut(files.count - paths.count)
    }

    /// What ejecting does, which is more than the last stick.
    static var ejectHelp: String {
        String(localized: "Pull out every USB stick of files at once. Suspending the machine does that too.")
    }

    /// Whether to offer pulling the USB sticks of files out of a machine: the app put one in during this run, or the
    /// machine was running already when the app was opened, and may have one from before.
    func canEjectSticks(_ id: UUID) -> Bool {
        running.contains(id) && sticksMayBeIn.contains(id) && !suspending.contains(id)
            // A Mac machine found running at launch takes no stick.
            && machines.first { $0.id == id }?.hasUSB == true
    }

    /// Note the machines found running as the app opens, which may hold a stick an earlier run of it put there.
    func noteRunningAtLaunch() { sticksMayBeIn.formUnion(running) }

    /// Pull every USB stick of files out of a running machine.
    func ejectSticks(_ id: UUID, ask: ((String, String, Int32) async -> String?)? = nil) async {
        guard let machine = machines.first(where: { $0.id == id }), running.contains(id) else { return }
        let answer = await (ask ?? control)(machine.disk, "usb-stick eject", 10_000)
        if answer == "ok" {
            sticksMayBeIn.remove(id)
            dismissStickNotices(of: id)
            Notices.shared.post(String(localized: "Ejected the USB sticks"), symbol: "eject")
            return
        }
        // A machine that has stopped since took its sticks with it.
        guard running.contains(id) else { return }
        // As `eject_all` in `stick.rs` says it: there is nothing to offer any more.
        if answer == "no USB stick was made for this machine" {
            sticksMayBeIn.remove(id)
            dismissStickNotices(of: id)
        }
        alert(String(localized: "“\(machine.name)” could not do that"),
              answer.map { Self.complaint($0) } ?? String(localized: "It is not responding. Try again, or use Force Stop."))
    }

    /// Take away the offers to eject sticks that are no longer in the machine.
    func dismissStickNotices(of id: UUID) {
        stickNotices.removeValue(forKey: id)?.forEach(Notices.shared.dismiss)
    }

    /// A complaint of the machine about files, as a sentence: the home folder written "~", and without the number the
    /// system gives an error.
    nonisolated static func complaint(_ answer: String, home: String = NSHomeDirectory()) -> String {
        sentence(answer.replacingOccurrences(of: home + "/", with: "~/")
            .replacingOccurrences(of: " \\(os error [0-9]+\\)", with: "", options: .regularExpression))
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

    /// What is said when the helper has taken `paths`, which it then goes on to deliver.
    nonisolated static func sentNotice(_ paths: [String]) -> String {
        if paths.count == 1 {
            return String(localized: "Sending “\((paths[0] as NSString).lastPathComponent)” to Downloads")
        }
        return holdsFolder(paths) ? String(localized: "Sending \(paths.count) items to Downloads")
            : String(localized: "Sending \(paths.count) files to Downloads")
    }

    /// What is said when `paths` are on a stick that is plugged into the machine. Nothing tells whether the system
    /// inside has noticed it, and some Linux desktops wait to be asked to open it.
    nonisolated static func stickNotice(_ paths: [String], system: Machine.System) -> String {
        let put = stickContents(paths)
        guard system != .windows else { return put }
        return put + ". " + String(localized: "Some Linux desktops need you to open it yourself.")
    }

    nonisolated private static func stickContents(_ paths: [String]) -> String {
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
        files.filter(\.isFileURL).map(\.path).filter { $0.hasPrefix("/") && Control.isOneLine($0) }
    }
}

extension Library {
    /// Put a picture of `machine`'s screen into `folder`, for the front of its export, and return the arguments that
    /// have `tar` take it from there. Nothing if there is none, or if either disk is encrypted: what was on the screen
    /// would then lie in the file for anyone to see.
    func exportedPicture(of machine: Machine, in folder: URL) -> [String] {
        guard ![machine.disk, machine.secondDisk].compactMap({ $0 }).contains(where: DiskPassword.isNeeded),
              let data = try? Data(contentsOf: picture(of: machine.id)), data.count <= MachinePreview.largestPicture,
              (try? data.write(to: folder.appendingPathComponent(MachinePreview.pictureName))) != nil else { return [] }
        return ["./" + MachinePreview.pictureName]
    }
}
