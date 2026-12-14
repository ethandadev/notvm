import SwiftUI

/// One of the key chords that stay with the Mac in immersive mode, as `notvm --shortcuts` writes it.
struct Shortcut: Equatable {
    /// `ctrl+option+return`
    var text: String

    /// The three of them, with the names `notvm` knows them by.
    enum Purpose: String, CaseIterable, Identifiable {
        case immersive, pause, shutdown

        var id: String { rawValue }
        // No dot: the settings are watched by key-value observing, which reads one as the start of a property's
        // name. A menu watching such a setting rebuilds itself without end.
        var setting: String { "shortcut-\(rawValue)" }
        var standard: String {
            switch self {
            case .immersive: "ctrl+option+return"
            case .pause: "ctrl+option+p"
            case .shutdown: "ctrl+option+q"
            }
        }
        var title: LocalizedStringKey {
            switch self {
            case .immersive: "Enter or leave immersive mode"
            case .pause: "Pause or resume"
            case .shutdown: "Shut down"
            }
        }
    }

    private static let modifiers: [(name: String, symbol: String, flag: NSEvent.ModifierFlags)] = [
        ("ctrl", "⌃", .control), ("option", "⌥", .option), ("shift", "⇧", .shift), ("cmd", "⌘", .command),
    ]

    /// Keys by the Mac's code for the place on the keyboard, with the names `notvm` knows.
    private static let keys: [UInt16: String] = [
        0: "a", 11: "b", 8: "c", 2: "d", 14: "e", 3: "f", 5: "g", 4: "h", 34: "i", 38: "j", 40: "k", 37: "l",
        46: "m", 45: "n", 31: "o", 35: "p", 12: "q", 15: "r", 1: "s", 17: "t", 32: "u", 9: "v", 13: "w", 7: "x",
        16: "y", 6: "z", 18: "1", 19: "2", 20: "3", 21: "4", 23: "5", 22: "6", 26: "7", 28: "8", 25: "9", 29: "0",
        36: "return", 48: "tab", 49: "space", 51: "backspace", 53: "escape", 117: "delete", 115: "home",
        119: "end", 116: "pageup", 121: "pagedown", 123: "left", 124: "right", 125: "down", 126: "up",
        122: "f1", 120: "f2", 99: "f3", 118: "f4", 96: "f5", 97: "f6", 98: "f7", 100: "f8", 101: "f9", 109: "f10",
        103: "f11", 111: "f12",
    ]

    private static let symbols = [
        "return": "↩", "tab": "⇥", "space": "Space", "backspace": "⌫", "escape": "⎋", "delete": "⌦",
        "home": "↖", "end": "↘", "pageup": "⇞", "pagedown": "⇟", "left": "←", "right": "→", "down": "↓", "up": "↑",
    ]

    init(text: String) {
        self.text = text
    }

    /// The chord just pressed. Nil if it is one the machine's programs might need: it takes two of Control, Option
    /// and Command.
    init?(keyCode: UInt16, flags: NSEvent.ModifierFlags) {
        guard let key = Self.keys[keyCode] else { return nil }
        let held = Self.modifiers.filter { flags.contains($0.flag) }
        guard held.filter({ $0.name != "shift" }).count >= 2 else { return nil }
        text = (held.map(\.name) + [key]).joined(separator: "+")
    }

    /// As menus write it.
    var label: String {
        var parts = text.split(separator: "+").map(String.init)
        let key = parts.popLast() ?? ""
        let held = Self.modifiers.filter { parts.contains($0.name) }.map(\.symbol).joined()
        return held + (Self.symbols[key] ?? key.uppercased())
    }

    /// As VoiceOver says it, the keys by name.
    var spoken: String {
        var parts = text.split(separator: "+").map(String.init)
        let key = parts.popLast() ?? ""
        let modifiers = [("ctrl", String(localized: "Control")), ("option", String(localized: "Option")),
                         ("shift", String(localized: "Shift")), ("cmd", String(localized: "Command"))]
        let names = [
            "return": String(localized: "Return"), "tab": String(localized: "Tab"), "space": String(localized: "Space"),
            "backspace": String(localized: "Delete"), "escape": String(localized: "Escape"),
            "delete": String(localized: "Forward Delete"), "home": String(localized: "Home"),
            "end": String(localized: "End"), "pageup": String(localized: "Page Up"),
            "pagedown": String(localized: "Page Down"), "left": String(localized: "Left Arrow"),
            "right": String(localized: "Right Arrow"), "down": String(localized: "Down Arrow"),
            "up": String(localized: "Up Arrow"),
        ]
        return (modifiers.filter { parts.contains($0.0) }.map(\.1) + [names[key] ?? key.uppercased()])
            .joined(separator: " ")
    }

    /// The chord as a menu item takes it. Function keys have no such form.
    var menuEquivalent: KeyboardShortcut? {
        var parts = text.split(separator: "+").map(String.init)
        let name = parts.popLast() ?? ""
        let named: [String: KeyEquivalent] = [
            "return": .return, "tab": .tab, "space": .space, "backspace": .delete, "delete": .deleteForward,
            "escape": .escape, "home": .home, "end": .end, "pageup": .pageUp, "pagedown": .pageDown,
            "left": .leftArrow, "right": .rightArrow, "up": .upArrow, "down": .downArrow,
        ]
        guard let key = named[name] ?? (name.count == 1 ? name.first.map { KeyEquivalent($0) } : nil) else {
            return nil
        }
        var modifiers: EventModifiers = []
        if parts.contains("ctrl") { modifiers.insert(.control) }
        if parts.contains("option") { modifiers.insert(.option) }
        if parts.contains("shift") { modifiers.insert(.shift) }
        if parts.contains("cmd") { modifiers.insert(.command) }
        return KeyboardShortcut(key, modifiers: modifiers)
    }

    static func stored(_ purpose: Purpose) -> Shortcut {
        Shortcut(text: UserDefaults.standard.string(forKey: purpose.setting) ?? purpose.standard)
    }
}

/// What the settings say about immersive mode, as options of `notvm`.
enum Immersion {
    static let display = "immersiveDisplay"
    /// The guest is given the strips beside a notch too.
    static let fillNotch = "immersiveFillsNotch"
    /// Command is sent as Control, and Control as Command.
    static let commandAsControl = "commandAsControl"

    static func options(display: String, shortcuts: [Shortcut.Purpose: Shortcut]) -> [String] {
        var options: [String] = []
        if !display.isEmpty { options += ["--immersive-display", display] }
        let changed = Shortcut.Purpose.allCases.compactMap { purpose in
            shortcuts[purpose].flatMap { $0.text == purpose.standard ? nil : "\(purpose.rawValue)=\($0.text)" }
        }
        if !changed.isEmpty { options += ["--shortcuts", changed.joined(separator: ",")] }
        return options
    }

    static var options: [String] {
        options(
            display: UserDefaults.standard.string(forKey: display) ?? "",
            shortcuts: Dictionary(uniqueKeysWithValues: Shortcut.Purpose.allCases.map { ($0, Shortcut.stored($0)) }))
            + (UserDefaults.standard.bool(forKey: fillNotch) ? ["--fill-notch"] : [])
            + (UserDefaults.standard.bool(forKey: commandAsControl) ? ["--command-as-control"] : [])
    }
}

/// A button that shows a shortcut and, once clicked, takes the next chord pressed as its new value.
private struct ShortcutRecorder: View {
    let purpose: Shortcut.Purpose
    @Binding var problem: String?
    @AppStorage private var text: String
    @State private var monitor: Any?

    init(_ purpose: Shortcut.Purpose, problem: Binding<String?>) {
        self.purpose = purpose
        _problem = problem
        _text = AppStorage(wrappedValue: purpose.standard, purpose.setting)
    }

    var body: some View {
        LabeledContent(purpose.title) {
            Button(monitor == nil ? Shortcut(text: text).label : String(localized: "Press keys…")) {
                monitor == nil ? record() : stop()
            }
            .monospaced()
            .accessibilityLabel(purpose.title)
            .accessibilityValue(monitor == nil ? Shortcut(text: text).spoken : String(localized: "Recording, press keys"))
            .accessibilityHint("Records a new shortcut. Escape cancels.")
        }
        .onDisappear(perform: stop)
        // Or every key pressed elsewhere in the app would go on being taken.
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didResignKeyNotification)) { _ in stop() }
    }

    private func record() {
        problem = nil
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            take(event)
            return nil
        }
        AccessibilityNotification.Announcement(String(localized: "Recording, press keys")).post()
    }

    /// Show why the chord pressed will not do, and say it to VoiceOver.
    private func refuse(_ why: String) {
        problem = why
        AccessibilityNotification.Announcement(why).post()
    }

    private func take(_ event: NSEvent) {
        let flags = event.modifierFlags.intersection([.control, .option, .shift, .command])
        if event.keyCode == 53, flags.isEmpty { return stop() }
        guard let pressed = Shortcut(keyCode: event.keyCode, flags: flags) else {
            refuse(String(localized: "Hold two of Control, Option and Command with another key."))
            return
        }
        let others = Shortcut.Purpose.allCases.filter { $0 != purpose }
        guard !others.contains(where: { Shortcut.stored($0) == pressed }) else {
            refuse(String(localized: "\(pressed.label) is already in use."))
            return
        }
        text = pressed.text
        problem = nil
        stop()
    }

    private func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }
}

struct ImmersiveSettings: View {
    @AppStorage(Immersion.display) private var display = ""
    @AppStorage(Immersion.fillNotch) private var fillNotch = false
    @State private var screens = NSScreen.screens.map(\.localizedName)
    @State private var trusted = AXIsProcessTrusted()
    @State private var problem: String?

    var body: some View {
        Section {
            Picker("Display", selection: $display) {
                Text("The one the window is on").tag("")
                ForEach(screens, id: \.self) { Text($0).tag($0) }
                if !display.isEmpty, !screens.contains(display) {
                    Text("\(display) (not connected)").tag(display)
                }
            }
            Toggle("Use the space beside the notch", isOn: $fillNotch)
            ForEach(Shortcut.Purpose.allCases) { ShortcutRecorder($0, problem: $problem) }
            if let problem {
                Text(problem).font(.callout).foregroundStyle(.red)
            }
            LabeledContent("Keyboard capture") {
                if trusted {
                    Label("Allowed", systemImage: "checkmark.circle.fill").foregroundStyle(.secondary)
                } else {
                    Button("Open System Settings…", action: openAccessibility)
                }
            }
        } header: {
            Text("Immersive mode")
        } footer: {
            Text(
                "Capture lets Command-Tab, Spotlight and other macOS shortcuts reach the machine; it needs notvm to be "
                    + "allowed under Accessibility. Command-Option-Escape always stays with the Mac. "
                    + "Using the space beside the notch hides what the machine draws behind the notch itself. "
                    + "Changes here apply the next time a machine starts.")
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            trusted = AXIsProcessTrusted()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didChangeScreenParametersNotification)) { _ in
            screens = NSScreen.screens.map(\.localizedName)
        }
    }

    private func openAccessibility() {
        // Puts notvm in the list there, and shows macOS's own explanation.
        let prompt = "AXTrustedCheckOptionPrompt" as CFString
        _ = AXIsProcessTrustedWithOptions([prompt: true] as CFDictionary)
        let pane = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        if let url = URL(string: pane) { NSWorkspace.shared.open(url) }
    }
}
