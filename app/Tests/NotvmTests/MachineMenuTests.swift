import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// The Machine menu, whose seldom used items are in submenus. No menu is opened.
@MainActor
@Suite(.serialized)
struct MachineMenuTests {
    /// A menu's items, each followed by those of its submenu.
    private func items(of menu: NSMenu) -> [NSMenuItem] {
        menu.update()
        return menu.items.filter { !$0.isSeparatorItem }.flatMap { [$0] + ($0.submenu.map(items) ?? []) }
    }

    private func world(_ name: String) throws -> (keep: Keep, machine: Machine) {
        let keep = try Keep(name)
        let machine = try keep.add(Machine(name: "One", system: .linux, disk: try keep.file("one.img").path))
        keep.library.stillLife = true
        keep.library.page = .machine(machine.id)
        return (keep, machine)
    }

    @Test func everyCommandIsStillThereAndTheMenuIsShorter() throws {
        let (keep, _) = try world("menu-all")
        let menu = NSHostingMenu(rootView: MachineCommands(library: keep.library).machineItems)
        let all = items(of: menu)
        let titles = Set(all.map(\.title))
        for title in ["Start", "Shut Down", "Restart…", "Force Stop…", "Float Small Window", "Quick Look", "Pause", "Suspend",
                      "Start Pinned", "Suspend All", "Pause All", "Shut Down All", "Show Window", "Keep on Top", "Safe Start", "Enter Immersive Mode",
                      "Type Clipboard into Machine", "Screen Size", "Send Files…", "Eject USB Sticks",
                      "Send Control-Alt-Delete", "Send Keys", "Copy Screenshot", "Copy Screenshot in 5 Seconds",
                      "Copy Text from the Screen", "Freeze Live Screen", "Save Screenshot…", "Record the Screen…",
                      "Record the Screen with Sound…", "Take Snapshot", "Duplicate", "Rename", "Export…",
                      "Show Disk in Finder", "Copy ssh Command", "Set Up SSH…", "Run x86-64 Programs…",
                      "Report a Problem with This Machine…", "Remove…"] {
            #expect(titles.contains(title), "\(title)")
        }
        #expect(menu.items.filter { !$0.isSeparatorItem }.count <= 26)
        let named = all.filter { !$0.isSeparatorItem }.map(\.title)
        #expect(Dictionary(grouping: named) { $0 }.filter { $1.count > 1 }.keys.sorted() == [])
        let keys = Dictionary(all.filter { !$0.keyEquivalent.isEmpty }.map { ($0.title, $0.keyEquivalent.lowercased()) },
                              uniquingKeysWith: { first, _ in first })
        for (title, key) in ["Start": "r", "Shut Down": ".", "Quick Look": "y", "Pause": "p", "Suspend": "s",
                             "Show Window": "w", "Type Clipboard into Machine": "v", "Copy Screenshot": "c",
                             "Save Screenshot…": "s", "Take Snapshot": "s", "Duplicate": "d", "Export…": "e",
                             "Show Disk in Finder": "r"] {
            #expect(keys[title] == key, "\(title)")
        }
    }

    /// With the submenu never opened, as someone who only uses the keys has it.
    @Test func aShortcutInASubmenuWorks() async throws {
        let (keep, machine) = try world("menu-keys")
        let library = keep.library
        var asked: [String] = []
        // Refused, so that nothing reaches the Mac's clipboard.
        library.control = { _, request, _ in
            asked.append(request)
            return "it is busy"
        }
        library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
        let menu = NSHostingMenu(rootView: MachineCommands(library: library).machineItems)
        menu.update()
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.command, .shift], timestamp: 0, windowNumber: 0,
            context: nil, characters: "c", charactersIgnoringModifiers: "c", isARepeat: false, keyCode: 8))
        #expect(menu.performKeyEquivalent(with: event))
        for _ in 0..<500 where !asked.contains(where: { $0.hasPrefix("screenshot 0") }) {
            try await Task.sleep(for: .milliseconds(5))
        }
        #expect(asked.contains { $0.hasPrefix("screenshot 0") })
    }
}
