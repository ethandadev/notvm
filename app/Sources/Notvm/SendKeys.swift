import SwiftUI

/// A chord that the Mac would keep for itself, or has no key for.
struct SentKey {
    /// The chord as `notvm ctl … key` takes it.
    let chord: String
    let name: String

    /// Those that mean something to `machine`: Windows has no text consoles, and a key of its own name.
    static func all(for machine: Machine?) -> [SentKey] {
        let windows = machine?.system == .windows
        return [
            SentKey(chord: "printscreen", name: String(localized: "Print Screen")),
            SentKey(chord: "alt+tab", name: String(localized: "Alt-Tab")),
            SentKey(chord: "alt+f4", name: String(localized: "Alt-F4")),
            SentKey(chord: "super", name: windows ? String(localized: "Windows Key") : String(localized: "Super Key")),
        ] + (windows ? [] : consoles)
    }

    /// The chords that change to another of Linux's consoles.
    private static var consoles: [SentKey] {
        [1, 2, 3, 7].map { SentKey(chord: "ctrl+alt+f\($0)", name: String(localized: "Control-Alt-F\($0)")) }
    }

    var switchesConsole: Bool { chord.hasPrefix("ctrl+alt+") }
}

/// Send Keys: the menu of chords that the Mac would keep for itself.
struct SendKeysMenu: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        // With no machine selected they are all there still, greyed, rather than a submenu with nothing in it.
        let keys = SentKey.all(for: machine)
        let ready = machine.map {
            library.running.contains($0.id) && $0.hasControls && library.statuses[$0.id]?.paused != true
        } ?? false
        Menu("Send Keys", systemImage: "keyboard.badge.ellipsis") {
            ForEach(keys.filter { !$0.switchesConsole }, id: \.chord, content: button)
            if keys.contains(where: \.switchesConsole) {
                Divider()
                ForEach(keys.filter(\.switchesConsole), id: \.chord, content: button)
            }
        }
        .disabled(!ready)
    }

    private func button(_ key: SentKey) -> some View {
        Button(key.name) { if let machine { library.send(key, to: machine.id) } }
    }
}

extension Library {
    func send(_ key: SentKey, to id: UUID) {
        Task {
            guard await ask("key \(key.chord)", of: id) else { return }
            Notices.shared.post(String(localized: "Sent \(key.name)"), symbol: "keyboard")
        }
    }
}

extension PaletteCommand {
    /// The same in the command palette, for a machine that is going on. Each verb is "keys" and the chord.
    @MainActor static func sendKeys(to machine: Machine, in library: Library) -> [PaletteCommand] {
        guard machine.hasControls, library.statuses[machine.id]?.paused != true else { return [] }
        return SentKey.all(for: machine).map { key in
            PaletteCommand(id: "keys \(key.chord) \(machine.id)",
                           title: String(localized: "Send \(key.name) to \(machine.name)"),
                           symbol: "keyboard.badge.ellipsis", tags: machine.tags ?? [], queryOnly: true) {
                library.send(key, to: machine.id)
            }
        }
    }
}
