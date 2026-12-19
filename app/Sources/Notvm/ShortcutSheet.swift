import SwiftUI

/// The keys that do something in a machine's window and in the app, in one place to look them up.
enum Cheatsheet {
    struct Row: Identifiable, Equatable {
        /// Each key by name, as the documentation spells them: ["Control", "Command", "F"].
        let keys: [String]
        let what: String
        var id: String { keys.joined(separator: "+") }
        /// As a menu writes it: ⌃⌘F.
        var glyphs: String {
            let marks = ["Control": "⌃", "Option": "⌥", "Shift": "⇧", "Command": "⌘", "Delete": "⌫", "Return": "↩"]
            return keys.map { marks[$0] ?? $0 }.joined()
        }
    }

    struct Group: Identifiable, Equatable {
        let title: String
        let rows: [Row]
        var id: String { title }
    }

    /// What the keys do inside a machine's window. The rows of this group are those of the table in
    /// docs/command-line.md, which a test keeps the same.
    static var inTheWindow: [Row] {
        [
            Row(keys: ["Command", "V"], what: String(localized: "Types the Mac’s clipboard into the machine")),
            Row(keys: ["Control", "Command", "F"], what: String(localized: "Full screen, and back")),
            Row(keys: ["Control", "Command", "C"], what: String(localized: "Copies a picture of the screen to the clipboard")),
            Row(keys: ["Control", "Command", "Delete"], what: String(localized: "Sends Control-Alt-Delete")),
        ]
    }

    /// The chords of immersive mode, as set for the machine, or the standard ones.
    static func immersive(_ choices: ImmersiveChoices = ImmersiveChoices()) -> [Row] {
        Shortcut.Purpose.allCases.map { purpose in
            let shortcut = choices.shortcut(purpose)
            let what = switch purpose {
            case .immersive: String(localized: "Enter or leave immersive mode")
            case .pause: String(localized: "Pause or resume")
            case .shutdown: String(localized: "Shut down")
            }
            return Row(keys: [shortcut.label], what: what)
        }
    }

    /// The menu shortcuts of the app, which are those of `App.swift` and `HelpMenu.swift`.
    static var inTheApp: [Row] {
        [
            Row(keys: ["Command", "N"], what: String(localized: "New machine")),
            Row(keys: ["Command", "O"], what: String(localized: "Use an existing disk")),
            Row(keys: ["Command", "K"], what: String(localized: "Command palette")),
            Row(keys: ["Command", "F"], what: String(localized: "Search the machines in the sidebar")),
            Row(keys: ["Return"], what: String(localized: "Start or resume the machine selected in the sidebar")),
            Row(keys: ["F2"], what: String(localized: "Rename the machine")),
            Row(keys: ["Command", "R"], what: String(localized: "Start or resume the machine")),
            Row(keys: ["Command", "."], what: String(localized: "Shut the machine down")),
            Row(keys: ["Command", "P"], what: String(localized: "Pause or resume the machine")),
            Row(keys: ["Option", "Command", "S"], what: String(localized: "Suspend the machine")),
            Row(keys: ["Command", "S"], what: String(localized: "Take a snapshot of the machine")),
            Row(keys: ["Command", "D"], what: String(localized: "Duplicate the machine")),
            Row(keys: ["Command", "E"], what: String(localized: "Export the machine as a file")),
            Row(keys: ["Shift", "Command", "S"], what: String(localized: "Save a screenshot of the machine")),
            Row(keys: ["Shift", "Command", "R"], what: String(localized: "Show the machine’s disk in Finder")),
            Row(keys: ["Shift", "Command", "W"], what: String(localized: "Show the machine’s window")),
            Row(keys: ["Shift", "Command", "V"], what: String(localized: "Type the clipboard into the machine")),
            Row(keys: ["Command", "1…6"], what: String(localized: "The parts of a machine’s page")),
        ]
    }

    static func groups(for choices: ImmersiveChoices = ImmersiveChoices(), commandAsControl: Bool) -> [Group] {
        var window = inTheWindow
        if commandAsControl {
            window.append(Row(keys: ["Command", "C"], what: String(localized: "Copy, in the machine (Command acts as Control)")))
        }
        return [
            Group(title: String(localized: "In a machine’s window"), rows: window),
            Group(title: String(localized: "In immersive mode"), rows: immersive(choices)),
            Group(title: String(localized: "In the app"), rows: inTheApp),
        ]
    }
}

/// The sizes the screen of a running machine can be given from the Machine menu.
struct ScreenPreset: Identifiable, Equatable {
    let title: String
    let size: ScreenSize
    var id: String { size.id }

    /// A width the screen can take is a multiple of 8, and a height an even number.
    static func aligned(_ width: Int, _ height: Int) -> ScreenSize {
        ScreenSize(width: max(640, width & ~7), height: max(480, height & ~1))
    }

    /// The common 16:9 and 16:10 sizes that fit `host`, the pixels of this Mac's display, and fractions of it.
    static func presets(host: ScreenSize?) -> [ScreenPreset] {
        var found: [ScreenPreset] = []
        func add(_ title: String, _ size: ScreenSize) {
            if !found.contains(where: { $0.size == size }) { found.append(ScreenPreset(title: title, size: size)) }
        }
        if let host {
            add(String(localized: "Fit This Display"), aligned(host.width, host.height))
            add(String(localized: "Three Quarters of This Display"), aligned(host.width * 3 / 4, host.height * 3 / 4))
            add(String(localized: "Half of This Display"), aligned(host.width / 2, host.height / 2))
        }
        let fixed: [(String, Int, Int)] = [
            ("16:9", 1280, 720), ("16:9", 1920, 1080), ("16:9", 2560, 1440),
            ("16:10", 1280, 800), ("16:10", 1920, 1200), ("16:10", 2560, 1600),
        ]
        for (ratio, width, height) in fixed where host.map({ width <= $0.width && height <= $0.height }) ?? true {
            add("\(width) × \(height) (\(ratio))", ScreenSize(width: width, height: height))
        }
        return found
    }
}

/// The Machine menu's list of sizes.
struct ScreenSizeMenu: View {
    let library: Library

    var body: some View {
        let machine = library.selected
        let usable = machine.map { library.running.contains($0.id) && $0.hasControls
            && library.statuses[$0.id]?.paused != true } ?? false
        Menu("Screen Size") {
            ForEach(ScreenPreset.presets(host: ScreenSize.ofThisMac)) { preset in
                Button(preset.title) {
                    guard let machine else { return }
                    library.resize(machine.id, to: preset.size)
                }
            }
        }
        .disabled(!usable)
    }
}

/// The window of the cheat sheet, from the Help menu.
struct ShortcutSheet: View {
    let library: Library
    @AppStorage(Immersion.commandAsControl) private var commandAsControl = false

    var body: some View {
        let choices = library.selected?.immersiveChoices() ?? ImmersiveChoices()
        Form {
            ForEach(Cheatsheet.groups(for: choices, commandAsControl: commandAsControl)) { group in
                Section(group.title) {
                    ForEach(group.rows) { row in
                        LabeledContent {
                            Text(row.glyphs).monospaced()
                                .accessibilityLabel(row.keys.joined(separator: " "))
                        } label: {
                            Text(row.what)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .frame(width: 460, height: 640)
    }
}

extension Library {
    /// Change the size of the screen of a running machine.
    func resize(_ id: UUID, to size: ScreenSize) {
        Task { _ = await ask("resize \(size.width)x\(size.height)", of: id) }
    }
}
