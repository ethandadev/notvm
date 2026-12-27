import SwiftUI

/// The keys that do something in a machine's window and in the app, in one place to look them up.
enum Cheatsheet {
    struct Row: Identifiable, Equatable {
        /// Each key by name, as the documentation spells them: ["Control", "Command", "F"].
        let keys: [String]
        let what: String
        var id: String { keys.joined(separator: "+") }
        /// As a menu writes it: ⌃⌘F.
        var glyphs: String { caps.joined() }
        /// The same, a cap to a key: a chord written out as one string, such as "⌃⌥P", is told apart into its keys.
        var caps: [String] {
            let marks = ["Control": "⌃", "Option": "⌥", "Shift": "⇧", "Command": "⌘", "Delete": "⌫", "Return": "↩"]
            let modifiers = Set("⌃⌥⇧⌘")
            return keys.flatMap { key -> [String] in
                if let mark = marks[key] { return [mark] }
                if key.count > 1, let first = key.first, modifiers.contains(first) { return key.map(String.init) }
                return [key]
            }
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
            Row(keys: ["Command", "V"], what: String(localized: "Type the Mac’s clipboard into the machine")),
            Row(keys: ["Control", "Command", "F"], what: String(localized: "Enter or leave full screen")),
            Row(keys: ["Control", "Command", "0, 1, 2"], what: String(localized: "Fit the picture to the window, or show it at 100% or 200%")),
            Row(keys: ["Control", "Command", "C"], what: String(localized: "Copy a picture of the screen")),
            Row(keys: ["Control", "Option", "L"], what: String(localized: "Freeze the picture, to select text and click links in it")),
            Row(keys: ["Control", "Command", "Delete"], what: String(localized: "Send Control-Alt-Delete")),
        ]
    }

    /// The chords of immersive mode, as set for the machine, or the standard ones.
    static func immersive(_ choices: ImmersiveChoices = ImmersiveChoices()) -> [Row] {
        Shortcut.Purpose.allCases.map { purpose in
            let shortcut = choices.shortcut(purpose)
            let what = switch purpose {
            case .immersive: String(localized: "Enter or leave immersive mode")
            case .pause: String(localized: "Pause or resume the machine")
            case .shutdown: String(localized: "Shut down the machine")
            }
            return Row(keys: [shortcut.label], what: what)
        }
    }

    /// The menu shortcuts of the app, which are those of `App.swift` and `HelpMenu.swift`.
    static var inTheApp: [Row] {
        [
            Row(keys: ["Command", "N"], what: String(localized: "Create a new machine")),
            Row(keys: ["Command", "O"], what: String(localized: "Use an existing disk")),
            Row(keys: ["Command", "K"], what: String(localized: "Open the command palette")),
            Row(keys: ["Command", "F"], what: String(localized: "Search the machines in the sidebar")),
            Row(keys: ["Return"], what: String(localized: "Start or resume the selected machine")),
            Row(keys: ["F2"], what: String(localized: "Rename the selected machine")),
            Row(keys: ["Space"], what: String(localized: "Look at the selected machine’s screen")),
            Row(keys: ["Command", "Y"], what: String(localized: "Open or close Quick Look")),
            Row(keys: ["Command", "R"], what: String(localized: "Start or resume the machine")),
            Row(keys: ["Command", "."], what: String(localized: "Shut down the machine")),
            Row(keys: ["Command", "P"], what: String(localized: "Pause or resume the machine")),
            Row(keys: ["Option", "Command", "S"], what: String(localized: "Suspend the machine")),
            Row(keys: ["Command", "S"], what: String(localized: "Take a snapshot of the machine")),
            Row(keys: ["Command", "D"], what: String(localized: "Duplicate the machine")),
            Row(keys: ["Command", "E"], what: String(localized: "Export the machine as a file")),
            Row(keys: ["Shift", "Command", "C"], what: String(localized: "Copy a screenshot of the machine")),
            Row(keys: ["Shift", "Command", "S"], what: String(localized: "Save a screenshot of the machine")),
            Row(keys: ["Shift", "Command", "R"], what: String(localized: "Show the machine’s disk in Finder")),
            Row(keys: ["Shift", "Command", "W"], what: String(localized: "Show the machine’s window")),
            Row(keys: ["Shift", "Command", "V"], what: String(localized: "Type the clipboard into the machine")),
            Row(keys: ["Command", "1…8"], what: String(localized: "Go to a part of a machine’s page")),
        ]
    }

    /// What Command and the keys that trade with it are in the machine.
    static func keys(for way: CommandKey) -> [Row] {
        let copy = Row(keys: ["Command", "C"], what: String(localized: "Copy inside the machine (Command acts as Control)"))
        let windows = String(localized: "The Windows or Super key")
        return switch way {
        case .meta: [Row(keys: ["Command"], what: windows)]
        case .control: [copy, Row(keys: ["Control"], what: windows)]
        case .alt: [Row(keys: ["Command"], what: String(localized: "Alt, and the right one AltGr")),
                    Row(keys: ["Option"], what: windows)]
        case .auto: [
                copy,
                Row(keys: ["Command"], what: String(localized: "Pressed and let go: the Windows or Super key")),
                Row(keys: ["Control"], what: windows),
            ]
        }
    }

    static func groups(for choices: ImmersiveChoices = ImmersiveChoices(), commandKey: CommandKey) -> [Group] {
        let window = inTheWindow + keys(for: commandKey)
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
        let machine = library.commandTarget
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
    @AppStorage(CommandKey.setting) private var commandKey = ""

    var body: some View {
        let choices = library.selected?.immersiveChoices() ?? ImmersiveChoices()
        let way = CommandKey.chosen(commandKey, switchedToControl: commandAsControl)
        Form {
            ForEach(Cheatsheet.groups(for: choices, commandKey: way)) { group in
                Section(group.title) {
                    ForEach(group.rows) { row in
                        LabeledContent {
                            HStack(spacing: 4) {
                                ForEach(Array(row.caps.enumerated()), id: \.offset) { _, cap in
                                    Text(cap)
                                        .font(.system(.callout, design: .rounded, weight: .medium))
                                        // One letter is nearly a circle, a word a capsule.
                                        .frame(minWidth: 16)
                                        .padding(.horizontal, 4)
                                        .frame(height: 22)
                                        .background(.quaternary.opacity(0.7), in: Capsule(style: .circular))
                                        .contrastEdge(Capsule(style: .circular))
                                }
                            }
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel(row.keys.joined(separator: " "))
                        } label: {
                            Text(row.what)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        // As tall as it was where there is room; where a display is set to larger text, shorter, and the form scrolls.
        .frame(width: 460)
        .frame(minHeight: 320, idealHeight: 640, maxHeight: 640)
        .roundControls()
    }
}

extension Library {
    /// Change the size of the screen of a running machine.
    func resize(_ id: UUID, to size: ScreenSize) {
        Task { _ = await ask("resize \(size.width)x\(size.height)", of: id) }
    }
}
