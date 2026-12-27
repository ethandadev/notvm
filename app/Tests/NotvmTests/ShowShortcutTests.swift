import AppKit
import Carbon.HIToolbox
import SwiftUI
import Testing

@testable import Notvm

/// The shortcut that shows notvm from anywhere. Nothing is registered with macOS here.
@MainActor
@Suite(.serialized)
struct ShowShortcutTests {
    @Test func aShortcutNeedsAModifier() {
        #expect(ShowShortcut.pressed(keyCode: 45, flags: []) == nil)
        #expect(ShowShortcut.pressed(keyCode: 45, flags: [.shift]) == nil)
        #expect(ShowShortcut.pressed(keyCode: 96, flags: []) == nil)
        #expect(ShowShortcut.pressed(keyCode: 45, flags: [.option, .command])?.text == "option+cmd+n")
        #expect(ShowShortcut.code(of: Shortcut(text: "shift+n")) == nil)
        let code = ShowShortcut.code(of: Shortcut(text: "ctrl+shift+n"))
        #expect(code?.key == 45)
        #expect(code?.modifiers == UInt32(controlKey | shiftKey))
    }

    @Test func oneThatNotvmOrMacOSUsesIsRefused() throws {
        let keep = try Keep("show-taken")
        keep.library.stillLife = true
        let machine = try keep.add(Machine(name: "One", system: .linux, disk: try keep.file("a.img").path))
        let menu = NSHostingMenu(rootView: MachineCommands(library: keep.library).machineItems)
        func taken(_ text: String, system: [(key: UInt32, modifiers: UInt32)] = []) -> String? {
            ShowShortcut.taken(Shortcut(text: text), menu: menu, machines: [machine], system: system)
        }
        // In the menu, one of them in a submenu.
        #expect(taken("cmd+d") == "notvm uses ⌘D already.")
        #expect(taken("shift+cmd+s") == "notvm uses ⇧⌘S already.")
        #expect(taken("ctrl+option+p") == "notvm uses ⌃⌥P in a machine’s window.")
        #expect(taken("cmd+space", system: [(49, UInt32(cmdKey))]) == "macOS uses ⌘Space already.")
        #expect(taken("ctrl+option+n") == nil)
    }

    @Test func oneThatAnotherAppHasIsSaidAndTheOldOneStays() {
        let shortcut = ShowShortcut.shared
        let own = shortcut.register
        defer {
            shortcut.register = own
            shortcut.clear()
        }
        shortcut.register = { _, _ in noErr }
        #expect(shortcut.choose(Shortcut(text: "ctrl+option+n"), menu: nil))
        #expect(ShowShortcut.chosen?.text == "ctrl+option+n")
        shortcut.register = { key, _ in key == 46 ? OSStatus(eventHotKeyExistsErr) : noErr }
        #expect(!shortcut.choose(Shortcut(text: "ctrl+option+m"), menu: nil))
        #expect(shortcut.problem == "Another app has ⌃⌥M already.")
        #expect(ShowShortcut.chosen?.text == "ctrl+option+n")
        shortcut.clear()
        #expect(ShowShortcut.chosen == nil)
    }

    @Test func aPressShowsTheMachineLastUsedAndHidesTheOneInFront() {
        let (a, b) = (UUID(), UUID())
        let running: [(id: UUID, pid: Int32, started: Date?)] = [
            (a, 100, Date(timeIntervalSince1970: 2)), (b, 200, Date(timeIntervalSince1970: 1)),
        ]
        func step(front: Int32?, last: UUID? = nil) -> ShowShortcut.Step {
            ShowShortcut.step(running: running, front: front, notvmInFront: false, last: last)
        }
        #expect(step(front: 200, last: a) == .hide(b, 200))
        #expect(step(front: 7, last: b) == .show(b, 200))
        #expect(step(front: 7) == .show(a, 100))
        #expect(step(front: 7, last: UUID()) == .show(a, 100))
        #expect(ShowShortcut.step(running: [], front: 7, notvmInFront: false, last: a) == .showNotvm)
        #expect(ShowShortcut.step(running: [], front: 7, notvmInFront: true, last: a) == .hideNotvm)
    }

    @Test func immersiveModeIsLeftBeforeHidingOrNothingIsHidden() async throws {
        let keep = try Keep("show-immersive")
        keep.library.stillLife = true
        let machine = try keep.add(Machine(name: "One", system: .linux, disk: try keep.file("a.img").path))
        var asked: [String] = []
        var immersive = true
        var leaves = true
        var hidden = 0
        keep.library.control = { _, request, _ in
            asked.append(request)
            if leaves { immersive = false }
            return "ok"
        }
        func press() async {
            await ShowShortcut.shared.hide(machine.id, in: keep.library, immersive: { immersive }) { hidden += 1 }
        }
        await press()
        #expect(asked == ["immersive off"])
        #expect(hidden == 1)
        await press()
        #expect(asked.count == 1)
        #expect(hidden == 2)
        (immersive, leaves) = (true, false)
        await press()
        #expect(hidden == 2)
    }
}

/// The setting, in light and dark. Drawn only when NOTVM_CARRY_SNAPSHOTS names a folder.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_CARRY_SNAPSHOTS"]?.isEmpty == false))
func showShortcutPictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_CARRY_SNAPSHOTS"]!)
    let shortcut = ShowShortcut.shared
    defer {
        UserDefaults.app.removeObject(forKey: Settings.showShortcut)
        shortcut.problem = nil
    }
    for (name, chosen, problem) in [("none", nil, nil), ("chosen", "ctrl+option+n", nil),
                                    ("taken", "ctrl+option+n", "Another app has ⌃⌥M already.")] as [(String, String?, String?)] {
        UserDefaults.app.set(chosen, forKey: Settings.showShortcut)
        shortcut.problem = problem
        for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
            let host = NSHostingView(rootView: Form { ShowShortcutSettings() }.formStyle(.grouped).defaultAppStorage(.app)
                .frame(width: 480, height: 200)
                .background(Color(nsColor: .windowBackgroundColor)))
            host.appearance = NSAppearance(named: appearance)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 200), styleMask: .borderless,
                                  backing: .buffered, defer: false)
            window.appearance = host.appearance
            window.contentView = host
            try await Task.sleep(for: .milliseconds(600))
            try CarryPictures.write(host, appearance, to: out.appendingPathComponent("shortcut-\(name)-\(mode).png"))
        }
    }
}
