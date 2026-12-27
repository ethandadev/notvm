import AppKit
import Carbon.HIToolbox
import Observation
import SwiftUI

/// The shortcut, chosen in Settings and none until then, that brings the machine last used to the front from any app
/// and hides it again. It is registered with `RegisterEventHotKey`, which needs no permission.
///
/// A machine's window belongs to a process of its own, which is brought forward and hidden as any other app is. While
/// immersive mode has the whole keyboard, the keys go to the machine and never arrive here.
@MainActor
@Observable
final class ShowShortcut {
    static let shared = ShowShortcut()

    /// Why the shortcut chosen does not work.
    var problem: String?
    /// Set while a new one is typed, when the old one is let go so that it can be typed again.
    var recording = false { didSet { if recording != oldValue { recording ? release() : reload() } } }

    @ObservationIgnored private weak var library: Library?
    @ObservationIgnored private var registered: EventHotKeyRef?
    @ObservationIgnored private var listening = false
    @ObservationIgnored private var inForce: String?
    /// Registers a key with macOS, and says how that went; tests answer for themselves and register nothing.
    @ObservationIgnored var register: (_ code: UInt32, _ modifiers: UInt32) -> OSStatus = { code, modifiers in
        TestRun.isOne ? noErr : ShowShortcut.shared.registerWithMacOS(code, modifiers)
    }

    static var chosen: Shortcut? {
        UserDefaults.app.string(forKey: Settings.showShortcut).map { Shortcut(text: $0) }
    }

    /// As the app opens.
    func start(_ library: Library) {
        self.library = library
        guard !TestRun.isOne else { return }
        // Reset All Settings takes the choice away behind this object's back.
        NotificationCenter.default.addObserver(forName: UserDefaults.didChangeNotification, object: nil,
                                               queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, !self.recording,
                      UserDefaults.app.string(forKey: Settings.showShortcut) != self.inForce else { return }
                self.reload()
            }
        }
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didActivateApplicationNotification,
                                                          object: nil, queue: .main) { [weak self] note in
            let pid = (note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)?.processIdentifier
            MainActor.assumeIsolated { self?.note(front: pid) }
        }
        // Once the app is up, and has somewhere to say that the shortcut was not to be had.
        Task {
            reload()
            if let problem { Notices.shared.post(problem, symbol: "keyboard", lasting: Notices.withAction) }
        }
    }

    // MARK: - Choosing

    /// The chord just pressed, if it has Command, Control or Option in it: without one it would be taken from typing.
    static func pressed(keyCode: UInt16, flags: NSEvent.ModifierFlags) -> Shortcut? {
        guard let key = Shortcut.keys[keyCode], !flags.isDisjoint(with: [.command, .control, .option]) else {
            return nil
        }
        let held: [(String, NSEvent.ModifierFlags)] = [
            ("ctrl", .control), ("option", .option), ("shift", .shift), ("cmd", .command),
        ]
        return Shortcut(text: (held.filter { flags.contains($0.1) }.map(\.0) + [key]).joined(separator: "+"))
    }

    /// The key and modifiers as `RegisterEventHotKey` takes them.
    static func code(of shortcut: Shortcut) -> (key: UInt32, modifiers: UInt32)? {
        var parts = shortcut.text.split(separator: "+").map(String.init)
        guard let name = parts.popLast(), let key = Shortcut.keys.first(where: { $0.value == name })?.key else {
            return nil
        }
        let flags = [("ctrl", controlKey), ("option", optionKey), ("shift", shiftKey), ("cmd", cmdKey)]
        let modifiers = flags.filter { parts.contains($0.0) }.reduce(0) { $0 | UInt32($1.1) }
        guard modifiers & UInt32(controlKey | optionKey | cmdKey) != 0 else { return nil }
        return (UInt32(key), modifiers)
    }

    /// Why `shortcut` cannot be had because notvm or macOS uses it, if one of them does.
    static func taken(_ shortcut: Shortcut, menu: NSMenu?, machines: [Machine],
                      system: [(key: UInt32, modifiers: UInt32)] = ShowShortcut.systemShortcuts()) -> String? {
        if let menu, let equivalent = shortcut.menuEquivalent, uses(menu, equivalent) {
            return String(localized: "notvm uses \(shortcut.label) already.")
        }
        let inside = machines.flatMap { machine in
            Shortcut.Purpose.allCases.map { machine.immersiveChoices().shortcut($0) }
        }
        if inside.contains(shortcut) || shortcut == .liveScreen {
            return String(localized: "notvm uses \(shortcut.label) in a machine’s window.")
        }
        if let code = code(of: shortcut), system.contains(where: { $0 == code }) {
            return String(localized: "macOS uses \(shortcut.label) already.")
        }
        return nil
    }

    /// Whether an item of `menu` or of a submenu answers to `shortcut`.
    static func uses(_ menu: NSMenu, _ shortcut: KeyboardShortcut) -> Bool {
        menu.update()
        var wanted: NSEvent.ModifierFlags = []
        if shortcut.modifiers.contains(.command) { wanted.insert(.command) }
        if shortcut.modifiers.contains(.option) { wanted.insert(.option) }
        if shortcut.modifiers.contains(.control) { wanted.insert(.control) }
        if shortcut.modifiers.contains(.shift) { wanted.insert(.shift) }
        return menu.items.contains { item in
            var held = item.keyEquivalentModifierMask.intersection([.command, .option, .control, .shift])
            // A capital stands for Shift.
            if item.keyEquivalent != item.keyEquivalent.lowercased() { held.insert(.shift) }
            return item.keyEquivalent.lowercased() == String(shortcut.key.character) && held == wanted
                || item.submenu.map { uses($0, shortcut) } == true
        }
    }

    /// The shortcuts macOS has in force, such as Spotlight's.
    nonisolated static func systemShortcuts() -> [(key: UInt32, modifiers: UInt32)] {
        var found: Unmanaged<CFArray>?
        guard CopySymbolicHotKeys(&found) == noErr,
              let list = found?.takeRetainedValue() as? [[String: Any]] else { return [] }
        return list.compactMap { entry in
            guard entry[kHISymbolicHotKeyEnabled as String] as? Bool == true,
                  let key = entry[kHISymbolicHotKeyCode as String] as? Int,
                  let modifiers = entry[kHISymbolicHotKeyModifiers as String] as? Int else { return nil }
            return (UInt32(truncatingIfNeeded: key), UInt32(truncatingIfNeeded: modifiers))
        }
    }

    /// Take `shortcut` as the one, unless something else has it, in which case the old one stays and why is said.
    @discardableResult
    func choose(_ shortcut: Shortcut, menu: NSMenu? = NSApp?.mainMenu) -> Bool {
        if let why = Self.taken(shortcut, menu: menu, machines: library?.machines ?? []) {
            problem = why
            return false
        }
        release()
        guard let why = take(shortcut) else {
            UserDefaults.app.set(shortcut.text, forKey: Settings.showShortcut)
            problem = nil
            return true
        }
        if recording == false { reload() }
        problem = why
        return false
    }

    func clear() {
        release()
        UserDefaults.app.removeObject(forKey: Settings.showShortcut)
        problem = nil
    }

    /// Register what is chosen, in place of what was.
    func reload() {
        release()
        inForce = UserDefaults.app.string(forKey: Settings.showShortcut)
        problem = Self.chosen.flatMap(take)
    }

    /// Nil when macOS has given it, and otherwise why not.
    private func take(_ shortcut: Shortcut) -> String? {
        guard let code = Self.code(of: shortcut) else {
            return String(localized: "Hold Command, Control or Option with another key.")
        }
        switch register(code.key, code.modifiers) {
        case noErr:
            inForce = shortcut.text
            return nil
        case OSStatus(eventHotKeyExistsErr):
            return String(localized: "Another app has \(shortcut.label) already.")
        default:
            return String(localized: "macOS does not allow \(shortcut.label) as a shortcut.")
        }
    }

    private func release() {
        if let registered { UnregisterEventHotKey(registered) }
        registered = nil
        inForce = nil
    }

    private func registerWithMacOS(_ code: UInt32, _ modifiers: UInt32) -> OSStatus {
        if !listening {
            var kind = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
            let status = InstallEventHandler(GetApplicationEventTarget(), { _, _, _ in
                MainActor.assumeIsolated { ShowShortcut.shared.fire() }
                return noErr
            }, 1, &kind, nil, nil)
            guard status == noErr else { return status }
            listening = true
        }
        // Exclusive, or macOS would not say that another app has it.
        return RegisterEventHotKey(code, modifiers, EventHotKeyID(signature: 0x6E74_766D, id: 1),
                                   GetApplicationEventTarget(), OptionBits(kEventHotKeyExclusive), &registered)
    }

    // MARK: - Pressing it

    enum Step: Equatable {
        case hide(UUID, Int32), show(UUID, Int32), showNotvm, hideNotvm
    }

    /// What a press does. `running` are the machines with a window and their processes, `front` the process in front,
    /// and `notvmInFront` whether that is notvm with its main window.
    static func step(running: [(id: UUID, pid: Int32, started: Date?)], front: Int32?, notvmInFront: Bool,
                     last: UUID?) -> Step {
        if let shown = running.first(where: { $0.pid == front }) { return .hide(shown.id, shown.pid) }
        let used = running.first { $0.id == last }
            ?? running.max { ($0.started ?? .distantPast) < ($1.started ?? .distantPast) }
        if let used { return .show(used.id, used.pid) }
        return notvmInFront ? .hideNotvm : .showNotvm
    }

    private static let lastKey = "lastShownMachine"

    private var running: [(id: UUID, pid: Int32, started: Date?)] {
        guard let library else { return [] }
        return library.machines.compactMap { machine in
            guard library.running.contains(machine.id),
                  let pid = library.statuses[machine.id]?.pid ?? library.processes[machine.id]?.processIdentifier
            else { return nil }
            return (machine.id, pid, machine.lastStarted)
        }
    }

    /// A machine's window came to the front, by whatever means: that is the one last used.
    private func note(front pid: Int32?) {
        guard let used = running.first(where: { $0.pid == pid }) else { return }
        UserDefaults.app.set(used.id.uuidString, forKey: Self.lastKey)
    }

    func fire() {
        guard let library else { return }
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        let notvmInFront = NSApp.isActive && NSApp.keyWindow?.identifier?.rawValue.hasPrefix("main") == true
        let last = UserDefaults.app.string(forKey: Self.lastKey).flatMap(UUID.init(uuidString:))
        switch Self.step(running: running, front: front, notvmInFront: notvmInFront, last: last) {
        case .hide(let id, let pid):
            guard let app = NSRunningApplication(processIdentifier: pid) else { return }
            Task { await hide(id, in: library, immersive: { Self.isImmersive(pid) }) { app.hide() } }
        case .show(_, let pid):
            guard let app = NSRunningApplication(processIdentifier: pid) else { return }
            Self.bringForward(app)
        case .showNotvm:
            NSApp.unhide(nil)
            library.showMainWindow?()
            NSApp.activate()
        case .hideNotvm:
            NSApp.hide(nil)
        }
    }

    /// Hide a machine's app. One in immersive mode is taken out of it first, and stays where it is if it does not leave:
    /// hidden as it is, it would come back with the Mac's menu bar and keyboard in no settled state.
    func hide(_ id: UUID, in library: Library, immersive: @escaping () -> Bool, hide: () -> Void) async {
        if immersive(), let machine = library.machines.first(where: { $0.id == id }) {
            guard await library.control(machine.disk, "immersive off", 2000) == "ok" else { return }
            // The machine says "ok" before it has left.
            for _ in 0..<40 where immersive() { try? await Task.sleep(for: .milliseconds(50)) }
            guard !immersive() else { return }
            try? await Task.sleep(for: .milliseconds(100))
        }
        hide()
    }

    /// Whether the process has the window of immersive mode up, which lies above the menu bar (`immersive.rs`). The
    /// window server tells layers and processes without any permission.
    static func isImmersive(_ pid: Int32) -> Bool {
        let windows = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
        return windows.contains {
            $0[kCGWindowOwnerPID as String] as? Int32 == pid && $0[kCGWindowLayer as String] as? Int == 25
        }
    }

    private static func bringForward(_ app: NSRunningApplication) {
        app.unhide()
        app.activate()
        Task {
            try? await Task.sleep(for: .milliseconds(150))
            guard NSWorkspace.shared.frontmostApplication?.processIdentifier != app.processIdentifier else { return }
            // macOS hands the front only from the app that has it: take it, and give it on.
            NSApp.activate()
            NSApp.yieldActivation(to: app)
            app.activate(from: .current)
        }
    }
}

/// Where the shortcut is chosen, on the Keyboard tab of the settings.
struct ShowShortcutSettings: View {
    @AppStorage(Settings.showShortcut) private var stored = ""
    @State private var monitor: Any?
    private let shortcut = ShowShortcut.shared

    var body: some View {
        Section {
            LabeledContent("Show notvm from anywhere") {
                Button(label) { monitor == nil ? record() : stop() }
                    .accessibilityLabel("Show notvm from anywhere")
                    .accessibilityValue(spoken)
                    .accessibilityHint("Records a new shortcut. Escape cancels.")
                if !stored.isEmpty, monitor == nil {
                    Button("Clear") { shortcut.clear() }
                        .accessibilityLabel("Clear the shortcut")
                }
            }
            if let problem = shortcut.problem {
                WarningLabel(text: problem, failed: true).font(.callout)
            }
        } footer: {
            Text("From any app, brings the window of the machine last used to the front, and hides it when it is there already. With no machine running, it shows notvm. A machine that has the whole keyboard in immersive mode gets the keys itself.")
        }
        .onDisappear(perform: stop)
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didResignKeyNotification)) { _ in stop() }
    }

    private var label: String {
        if monitor != nil { return String(localized: "Press keys…") }
        return stored.isEmpty ? String(localized: "Record Shortcut") : Shortcut(text: stored).label
    }

    private var spoken: String {
        if monitor != nil { return String(localized: "Recording, press keys") }
        return stored.isEmpty ? String(localized: "None") : Shortcut(text: stored).spoken
    }

    private func record() {
        shortcut.problem = nil
        shortcut.recording = true
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            take(event)
            return nil
        }
        AccessibilityNotification.Announcement(String(localized: "Recording, press keys")).post()
    }

    private func take(_ event: NSEvent) {
        let flags = event.modifierFlags.intersection([.control, .option, .shift, .command])
        if event.keyCode == 53, flags.isEmpty { return stop() }
        guard let pressed = ShowShortcut.pressed(keyCode: event.keyCode, flags: flags) else {
            shortcut.problem = String(localized: "Hold Command, Control or Option with another key.")
            announce()
            return
        }
        guard shortcut.choose(pressed) else { return announce() }
        stop()
    }

    private func announce() {
        if let problem = shortcut.problem { AccessibilityNotification.Announcement(problem).post() }
    }

    private func stop() {
        guard let monitor else { return }
        NSEvent.removeMonitor(monitor)
        self.monitor = nil
        // Why the last keys would not do stays up.
        let why = shortcut.problem
        shortcut.recording = false
        shortcut.problem = shortcut.problem ?? why
    }
}
