import Foundation
import SwiftUI
import Testing

@testable import Notvm

/// The app's part in Live Screen: asking the machine's window for it.
@MainActor
private func machine(_ name: String, _ system: Machine.System = .linux) throws -> (Keep, Machine) {
    let keep = try Keep(name)
    keep.library.stillLife = true
    let machine = try keep.add(Machine(name: "Debian", system: system, disk: try keep.file("a.img").path))
    // No process to bring to the front.
    keep.library.pose(machine.id, .init(running: true, pid: 0))
    return (keep, machine)
}

@MainActor @Test func theWindowIsAskedOnceToFreeze() async throws {
    let (keep, machine) = try machine("live")
    var asked: [String] = []
    keep.library.control = { _, request, _ in
        asked.append(request)
        return "ok"
    }
    let command = PaletteCommand.all(in: keep.library, hooks: .init()).first { $0.id == "live \(machine.id)" }
    #expect(command?.title == "Freeze Live Screen of Debian")
    await keep.library.freezeScreen(of: machine.id).value
    #expect(asked == ["live-screen on"])
    #expect(keep.library.problem == nil)
}

/// Whether the menu's item can be chosen.
@MainActor private func enabled(_ keep: Keep, _ machine: Machine) -> Bool {
    let menu = NSHostingMenu(rootView: LiveScreenButton(library: keep.library, machine: machine))
    menu.update()
    return menu.items.first?.isEnabled == true
}

@MainActor @Test func aMachineOfAnOlderNotvmHasItGreyedOut() async throws {
    let (keep, machine) = try machine("live-older")
    var answer: String? = "unknown request"
    keep.library.control = { _, _, _ in answer }
    #expect(enabled(keep, machine))
    await keep.library.noteLiveScreen(of: machine.id)?.value
    #expect(!enabled(keep, machine))
    #expect(keep.library.whyNoLiveScreen(machine)?.contains("start it again") == true)
    #expect(!PaletteCommand.all(in: keep.library, hooks: .init()).contains { $0.id == "live \(machine.id)" })
    // Started again, by this notvm or one too busy to answer in time.
    for next in ["live-screen yes", nil] {
        keep.library.withoutLiveScreen = [machine.id]
        answer = next
        await keep.library.noteLiveScreen(of: machine.id)?.value
        #expect(enabled(keep, machine))
    }
    answer = "live-screen no"
    await keep.library.noteLiveScreen(of: machine.id)?.value
    #expect(!enabled(keep, machine))
}

@MainActor @Test func itsShortcutIsNothingElses() throws {
    #expect(ShowShortcut.taken(.liveScreen, menu: nil, machines: [], system: [])?.contains("in a machine’s window") == true)
    #expect(!Shortcut.Purpose.allCases.contains { ImmersiveChoices().shortcut($0) == .liveScreen })
    #expect(Cheatsheet.inTheWindow.contains { $0.glyphs == "⌃⌥L" })
}

@MainActor @Test func aMacHasNoLiveScreen() throws {
    let (keep, machine) = try machine("live-mac", .macos)
    #expect(!PaletteCommand.all(in: keep.library, hooks: .init()).contains { $0.id == "live \(machine.id)" })
    #expect(!enabled(keep, machine))
}
