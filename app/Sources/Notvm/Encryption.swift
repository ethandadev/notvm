import AppKit
import Security

/// Encrypted disks in the app. The engine does the encryption; the app asks for the password, hands it to notvm on a
/// pipe (never as an argument or an environment variable), and keeps it only in the Keychain, only if asked to.
enum DiskPassword {
    /// The fewest characters of a new password, and the most bytes of any, as notvm has them.
    static let fewest = 8, longest = 1024

    static var warning: String {
        String(localized: "Nobody can recover this password, not even notvm. If it is lost, so is everything on the disk.")
    }

    static func isNeeded(_ disk: String) -> Bool { (disk as NSString).pathExtension.lowercased() == "nenc" }

    /// Whether what is on the machine's screen may be of an encrypted disk, so that no picture of it is kept.
    static func hidesScreen(_ machine: Machine) -> Bool {
        isNeeded(machine.disk) || machine.secondDisk.map(isNeeded) == true
    }

    /// Why `new`, typed again as `again`, cannot be a disk's password; nil when it can.
    static func refusal(_ new: String, again: String) -> String? {
        if new.unicodeScalars.count < fewest { return String(localized: "The password needs at least 8 characters.") }
        // notvm reads one line.
        if input([new]) == nil || new.contains(where: \.isNewline) {
            return String(localized: "The password is too long, or holds a line break.")
        }
        if new != again { return String(localized: "The two passwords differ.") }
        return nil
    }

    static var unusable: String {
        String(localized: "The password holds a line break or is too long. Type it again.")
    }

    /// A password that is to open a disk, without the one line break it may end in, which came with it by mistake:
    /// up to 1.5.0 notvm read the line before the break, and the disk opened.
    static func opening(_ password: String) -> String {
        var scalars = password.unicodeScalars
        let last = scalars.last
        if last == "\n" || last == "\r" { scalars.removeLast() }
        if last == "\n", scalars.last == "\r" { scalars.removeLast() }
        return String(scalars)
    }

    /// What notvm reads `secrets` from: a line each. Nil if one of them would not stay one line, however it was come by:
    /// the lines after it would be taken for others, and what is left over is typed into the machine's console.
    static func input(_ secrets: [String]) -> Data? {
        guard secrets.allSatisfy({ $0.utf8.count <= longest && !$0.unicodeScalars.contains { $0 == "\n" || $0 == "\r" } })
        else { return nil }
        return Data(secrets.map { $0 + "\n" }.joined().utf8)
    }

    /// Whether notvm's complaint is that the password did not open the disk.
    static func isWrong(_ why: String?) -> Bool { why?.localizedCaseInsensitiveContains("wrong password") == true }

    /// Run `program`, writing each of `secrets` to it as a line of standard input. Its status and what it complained.
    static func feed(_ program: URL, _ arguments: [String], _ secrets: [String]) async -> (Int32, String)? {
        guard let lines = input(secrets) else { return (1, unusable) }
        return await Task.detached { () -> (Int32, String)? in
            let process = Process()
            let (input, complaints) = (Library.machineInput(), Pipe())
            process.executableURL = program
            process.arguments = arguments
            process.standardInput = input
            process.standardOutput = FileHandle.nullDevice
            process.standardError = complaints
            guard (try? process.run()) != nil else { return nil }
            try? input.fileHandleForWriting.write(contentsOf: lines)
            try? input.fileHandleForWriting.close()
            let said = complaints.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            return (process.terminationStatus, String(decoding: said, as: UTF8.self))
        }.value
    }
}

/// The password a new disk is to have, and whether it is to be kept.
struct DiskLock: Equatable {
    let password: String
    let remember: Bool
}

/// Where passwords come from and are kept; tests give their own, and neither ask nor touch the Keychain.
struct DiskSecrets {
    /// The saved password of a machine, if one was asked to be kept.
    var saved: (UUID) -> String? = { DiskKeychain.read($0.uuidString) }
    var save: (UUID, String) -> Bool = { DiskKeychain.save($1, account: $0.uuidString) }
    /// The same of a machine's second disk, which has a password of its own.
    var savedSecond: (UUID) -> String? = { DiskKeychain.read($0.uuidString + ".second") }
    var saveSecond: (UUID, String) -> Bool = { DiskKeychain.save($1, account: $0.uuidString + ".second") }
    /// Forget what was saved under an account: a machine's number, with ".second" for its second disk.
    var forget: (String) -> Void = { DiskKeychain.forget($0) }
    /// Ask for the password of a new second disk of the machine of this name. Nil when cancelled.
    var askNew: @MainActor (String) -> DiskLock? = { DiskAlerts.choose($0) }
    /// Ask for the password of the machine of this name: it, and whether to keep it. Nil when cancelled.
    var ask: @MainActor (String) -> (password: String, remember: Bool)? = { DiskAlerts.unlock($0) }
    /// Ask for a disk's old password and its new one. Nil when cancelled.
    /// The second argument names the first disk's file, where the machine has an encrypted second one too.
    var askChange: @MainActor (String, String?) -> (old: String, new: String)? = { DiskAlerts.change($0, only: $1) }
}

/// The generic passwords of the service notvm's command line reads too, one for each machine.
enum DiskKeychain {
    private static func query(_ account: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "notvm disk",
         kSecAttrAccount as String: account]
    }

    static func read(_ account: String) -> String? {
        var wanted = query(account)
        wanted[kSecReturnData as String] = true
        var found: CFTypeRef?
        guard SecItemCopyMatching(wanted as CFDictionary, &found) == errSecSuccess, let data = found as? Data else {
            return nil
        }
        return String(data: data, encoding: .utf8)
    }

    static func save(_ password: String, account: String) -> Bool {
        forget(account)
        var item = query(account)
        item[kSecValueData as String] = Data(password.utf8)
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }

    static func forget(_ account: String) {
        SecItemDelete(query(account) as CFDictionary)
    }
}

/// The two questions, as alerts: a machine is started from the menu bar and Shortcuts too, with no window to hang a
/// sheet on.
@MainActor
enum DiskAlerts {
    private static func field(_ placeholder: String, y: CGFloat) -> NSSecureTextField {
        let field = NSSecureTextField(frame: NSRect(x: 0, y: y, width: 260, height: 24))
        field.placeholderString = placeholder
        field.setAccessibilityLabel(placeholder)
        return field
    }

    /// The question for a password, with where it is typed and whether it is to be kept.
    static func unlockQuestion(_ name: String) -> (alert: NSAlert, password: NSSecureTextField, remember: NSButton) {
        let alert = NSAlert()
        alert.messageText = String(localized: "Password for “\(name)”")
        alert.informativeText = String(localized: "Its disk is encrypted.")
        let password = field(String(localized: "Password"), y: 28)
        let remember = NSButton(checkboxWithTitle: String(localized: "Keep it in my Keychain"), target: nil, action: nil)
        remember.frame = NSRect(x: 0, y: 0, width: 260, height: 20)
        let view = NSView(frame: NSRect(x: 0, y: 0, width: 260, height: 52))
        view.addSubview(password)
        view.addSubview(remember)
        alert.accessoryView = view
        alert.addButton(withTitle: String(localized: "Unlock"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.window.initialFirstResponder = password
        return (alert, password, remember)
    }

    static func unlock(_ name: String) -> (password: String, remember: Bool)? {
        let (alert, password, remember) = unlockQuestion(name)
        NSApp?.activate()
        guard alert.runModal() == .alertFirstButtonReturn, !password.stringValue.isEmpty else { return nil }
        return (password.stringValue, remember.state == .on)
    }

    /// The question for the password of a new second disk, with `problem` said of what was typed before.
    static func newQuestion(
        _ name: String, problem: String?
    ) -> (alert: NSAlert, new: NSSecureTextField, again: NSSecureTextField, remember: NSButton) {
        let alert = NSAlert()
        alert.messageText = String(localized: "Password for the new second disk of “\(name)”")
        alert.informativeText = [problem, DiskPassword.warning].compactMap { $0 }.joined(separator: "\n\n")
        let new = field(String(localized: "Password"), y: 60)
        let again = field(String(localized: "Password again"), y: 28)
        let remember = NSButton(checkboxWithTitle: String(localized: "Keep it in my Keychain"), target: nil, action: nil)
        remember.frame = NSRect(x: 0, y: 0, width: 260, height: 20)
        let view = NSView(frame: NSRect(x: 0, y: 0, width: 260, height: 84))
        [new, again, remember].forEach(view.addSubview)
        (new.nextKeyView, again.nextKeyView) = (again, new)
        alert.accessoryView = view
        alert.addButton(withTitle: String(localized: "Make Disk"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.window.initialFirstResponder = new
        return (alert, new, again, remember)
    }

    static func choose(_ name: String) -> DiskLock? {
        var problem: String?
        while true {
            let (alert, new, again, remember) = newQuestion(name, problem: problem)
            NSApp?.activate()
            guard alert.runModal() == .alertFirstButtonReturn else { return nil }
            problem = DiskPassword.refusal(new.stringValue, again: again.stringValue)
            if problem == nil { return DiskLock(password: new.stringValue, remember: remember.state == .on) }
        }
    }

    /// The question for a disk's old and new password, with `problem` said of what was typed before.
    static func changeQuestion(
        _ name: String, problem: String?, only disk: String? = nil
    ) -> (alert: NSAlert, old: NSSecureTextField, new: NSSecureTextField, again: NSSecureTextField) {
        let alert = NSAlert()
        alert.messageText = String(localized: "Change the disk password of “\(name)”")
        let which = disk.map { String(localized: "This changes the password of the first disk, “\($0)”, not of the second.") }
        alert.informativeText = [problem, which, DiskPassword.warning, String(
            localized: "Copies and snapshots made before still open with the old password.")]
            .compactMap { $0 }.joined(separator: "\n\n")
        let old = field(String(localized: "Current password"), y: 64)
        let new = field(String(localized: "New password"), y: 32)
        let again = field(String(localized: "New password again"), y: 0)
        let view = NSView(frame: NSRect(x: 0, y: 0, width: 260, height: 88))
        [old, new, again].forEach(view.addSubview)
        (old.nextKeyView, new.nextKeyView, again.nextKeyView) = (new, again, old)
        alert.accessoryView = view
        alert.addButton(withTitle: String(localized: "Change Password"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.window.initialFirstResponder = old
        return (alert, old, new, again)
    }

    static func change(_ name: String, only disk: String? = nil) -> (old: String, new: String)? {
        var problem: String?
        while true {
            let (alert, old, new, again) = changeQuestion(name, problem: problem, only: disk)
            NSApp?.activate()
            guard alert.runModal() == .alertFirstButtonReturn else { return nil }
            problem = DiskPassword.refusal(new.stringValue, again: again.stringValue)
            if problem == nil { return (old.stringValue, new.stringValue) }
        }
    }
}

extension Library {
    /// The password that opens `machine`'s disk, or its `second` one: the saved one, or the one asked for. Nil, with the
    /// reason said where there is one, when there is none. `unattended` asks nothing.
    func diskPassword(for machine: Machine, unattended: Bool, second: Bool = false) -> String? {
        if !second, let typed = passwordInHand[machine.id] { return typed }
        if let saved = savedPassword(of: machine, second: second) { return DiskPassword.opening(saved) }
        let cannot = String(localized: "Cannot start “\(machine.name)”")
        if unattended {
            alert(cannot, String(localized: """
                Its disk is encrypted. Start it in notvm to type the password, or have notvm keep it in your Keychain.
                """))
            return nil
        }
        // The second disk is named by its file, so that it is not taken for the machine's own.
        let disk = second ? (machine.secondDisk ?? "" as String) : ""
        guard let answer = diskSecrets.ask(second ? (disk as NSString).lastPathComponent : machine.name) else { return nil }
        let password = DiskPassword.opening(answer.password)
        let kept = answer.remember ? password : nil
        if second { toKeepSecond[machine.id] = kept } else { toKeep[machine.id] = kept }
        return password
    }

    private func savedPassword(of machine: Machine, second: Bool = false) -> String? {
        (second ? unopenedSecond : unopened).contains(machine.id)
            ? nil : (second ? diskSecrets.savedSecond : diskSecrets.saved)(machine.id)
    }

    /// The passwords typed for `id` have opened its disks: keep them, if that was asked.
    func opened(_ id: UUID) {
        let typed = (toKeep.removeValue(forKey: id), toKeepSecond.removeValue(forKey: id))
        guard let machine = machines.first(where: { $0.id == id }) else { return }
        if let password = typed.0 { keep(password, for: machine) }
        if let password = typed.1 { keep(password, for: machine, second: true) }
    }

    private func keep(_ password: String, for machine: Machine, second: Bool = false) {
        if (second ? diskSecrets.saveSecond : diskSecrets.save)(machine.id, password) {
            if second { unopenedSecond.remove(machine.id) } else { unopened.remove(machine.id) }
            return
        }
        alert(String(localized: "The password was not kept"),
              String(localized: "The Keychain refused it, so “\(machine.name)” will ask again."))
    }

    /// The second disk `machine` had is no longer its own, or is gone: so is its saved password, and the one in hand.
    func forgetSecondPassword(of machine: Machine) {
        guard machine.secondDisk.map(DiskPassword.isNeeded) == true else { return }
        diskSecrets.forget(machine.id.uuidString + ".second")
        toKeepSecond[machine.id] = nil
        unopenedSecond.remove(machine.id)
    }

    /// A new machine whose disk notvm makes encrypted. Nil, with the problem said, if it could not.
    func createEncrypted(name: String, system: Machine.System, gigabytes: Int, installer: URL?, password: String,
                         remember: Bool) async -> UUID? {
        var machine = newMachine(name: name, system: system, installer: installer)
        let disk = disks.appendingPathComponent("\(machine.id.uuidString).nenc")
        if let why = diskVolume.refusal(gigabytes) {
            problem = why
            return nil
        }
        do {
            try FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
        } catch {
            problem = String(localized: "Could not make the disk: \(error.localizedDescription)")
            return nil
        }
        // notvm counts in billions of bytes.
        let billions = ((UInt64(gigabytes) << 30) + 999_999_999) / 1_000_000_000
        let made = await DiskPassword.feed(
            binary, ["img", "create", "--encrypt", disk.path, "--size", String(billions), "--password-stdin"],
            [password])
        guard let made, made.0 == 0 else {
            let why = made.map { Self.sentence($0.1) } ?? String(localized: "Part of notvm is missing. Download notvm again.")
            problem = String(localized: "Could not make the disk: \(why)")
            return nil
        }
        machine.disk = disk.path
        machines.append(machine)
        save()
        if remember { keep(password, for: machine) }
        return machine.id
    }

    /// Make an encrypted second drive of `gigabytes` for `machine`, with a password that is asked for, and give it to it.
    @discardableResult
    func addEncryptedSecondDisk(to machine: Machine, gigabytes: Int) -> Task<Void, Never>? {
        let second = { [unowned self] in machines.first { $0.id == machine.id }.map(\.secondDisk) }
        let before = second()
        guard !busy.contains(machine.id), before != nil, let lock = diskSecrets.askNew(machine.name),
              // The question was on screen for as long as the person took.
              !busy.contains(machine.id), second() == before else { return nil }
        try? FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
        let file = freeDataDisk(for: machine.name, ending: "nenc")
        activity[machine.id] = String(localized: "Making disk…")
        return Task {
            defer { activity[machine.id] = nil }
            let made = await DiskPassword.feed(
                binary, ["img", "create", "--encrypt", file.path, "--size", String(gigabytes), "--password-stdin"],
                [lock.password])
            guard let made, made.0 == 0 else {
                let why = made.map { Self.sentence($0.1) }
                    ?? String(localized: "Part of notvm is missing. Download notvm again.")
                problem = String(localized: "Could not make the disk: \(why)")
                return
            }
            guard second() == before, var changed = machines.first(where: { $0.id == machine.id }) else {
                // Made above, and nobody's.
                try? FileManager.default.removeItem(at: file)
                return
            }
            changed.secondDisk = file.path
            update(changed)
            if lock.remember { keep(lock.password, for: changed, second: true) }
        }
    }

    /// Whether the disk password can be changed now. Not while suspended: the saved state would not fit the disk.
    func canChangePassword(_ machine: Machine) -> Bool {
        DiskPassword.isNeeded(machine.disk) && !running.contains(machine.id) && !busy.contains(machine.id)
            && !isSuspended(machine)
    }

    func changePassword(_ machine: Machine) async {
        let first = machine.secondDisk.map(DiskPassword.isNeeded) == true
            ? (machine.disk as NSString).lastPathComponent : nil
        guard canChangePassword(machine), let asked = diskSecrets.askChange(machine.name, first) else { return }
        activity[machine.id] = String(localized: "Changing password…")
        defer { activity[machine.id] = nil }
        let done = await DiskPassword.feed(
            binary, ["img", "passwd", machine.disk, "--password-stdin"],
            [DiskPassword.opening(asked.old), asked.new])
        guard let done, done.0 == 0 else {
            alert(String(localized: "The password was not changed"),
                  done.map { Self.sentence($0.1) } ?? String(localized: "Part of notvm is missing. Download notvm again."))
            return
        }
        // What was saved is now wrong.
        if diskSecrets.saved(machine.id) != nil { keep(asked.new, for: machine) }
        Notices.shared.post(String(localized: "Changed the disk password of “\(machine.name)”"), symbol: "key")
    }

    /// Make an encrypted disk larger, which notvm does with its password.
    func growEncrypted(_ machine: Machine, toGigabytes size: Int) -> Task<Void, Never>? {
        var remember = false
        var typed: String?
        if savedPassword(of: machine) == nil {
            guard let answer = diskSecrets.ask(machine.name) else { return nil }
            (typed, remember) = (answer.password, answer.remember)
        }
        guard let password = (typed ?? savedPassword(of: machine)).map(DiskPassword.opening) else { return nil }
        let billions = ((UInt64(size) << 30) + 999_999_999) / 1_000_000_000
        activity[machine.id] = String(localized: "Growing disk…")
        return Task {
            let done = await DiskPassword.feed(
                binary, ["img", "grow", machine.disk, String(billions), "--password-stdin"], [password])
            activity[machine.id] = nil
            if let done, done.0 != 0 {
                problem = Self.sentence(done.1)
                // As at a start: another is asked for the next time, not the same one tried again.
                if DiskPassword.isWrong(done.1) || done.1 == DiskPassword.unusable { unopened.insert(machine.id) }
            }
            if let done, done.0 == 0, remember { keep(password, for: machine) }
        }
    }
}
