import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Send Keys: what goes to the machine, what each system is offered, and who is offered nothing.
@MainActor
private func running(_ keep: Keep, _ system: Machine.System, paused: Bool = false) throws -> Machine {
    keep.library.stillLife = true
    let machine = try keep.add(Machine(name: "\(system.rawValue) box", system: system,
                                       disk: try keep.file("\(system.rawValue).img").path))
    // A machine says it is paused in its status, which takes a process to say it of.
    keep.library.pose(machine.id, .init(running: true, paused: paused, pid: 4242))
    return machine
}

@MainActor
private func commands(_ keep: Keep) -> [PaletteCommand] {
    PaletteCommand.all(in: keep.library, hooks: .init()).filter { $0.id.hasPrefix("keys ") }
}

/// The titles in the submenu, with "-" for a divider.
@MainActor
private func submenu(_ keep: Keep, _ machine: Machine) throws -> [String] {
    let menu = NSHostingMenu(rootView: SendKeysMenu(library: keep.library, machine: machine))
    menu.update()
    let inner = try #require(menu.items.first { $0.title == "Send Keys" }?.submenu)
    inner.update()
    return inner.items.map { $0.isSeparatorItem ? "-" : $0.title }
}

@MainActor @Test func eachKeyIsSentAsItsChord() async throws {
    let keep = try Keep("keys")
    let machine = try running(keep, .linux)
    var asked: [String] = []
    keep.library.control = { _, request, _ in
        asked.append(request)
        return "ok"
    }
    for (index, command) in commands(keep).enumerated() {
        command.run()
        while asked.count <= index { try await Task.sleep(for: .milliseconds(5)) }
    }
    #expect(asked == ["key printscreen", "key alt+tab", "key alt+f4", "key super", "key ctrl+alt+f1",
                      "key ctrl+alt+f2", "key ctrl+alt+f3", "key ctrl+alt+f7"])
    #expect(commands(keep).allSatisfy { $0.queryOnly && $0.id.hasSuffix(" \(machine.id)") })
    #expect(commands(keep).first?.title == "Send Print Screen to Linux box")
    while !Notices.shared.items.contains(where: { $0.text == "Sent Control-Alt-F7" }) {
        try await Task.sleep(for: .milliseconds(5))
    }
}

@MainActor @Test func theMenuOfKeysSuitsTheSystem() throws {
    let keep = try Keep("menus")
    let linux = try running(keep, .linux)
    let windows = try running(keep, .windows)
    let common = ["Print Screen", "Alt-Tab", "Alt-F4"]
    #expect(try submenu(keep, windows) == common + ["Windows Key"])
    #expect(try submenu(keep, linux) == common + ["Super Key", "-", "Control-Alt-F1", "Control-Alt-F2",
                                                  "Control-Alt-F3", "Control-Alt-F7"])
}

@MainActor @Test func aPausedMachineOrAMacIsSentNoKeys() throws {
    let keep = try Keep("nokeys")
    let paused = try running(keep, .linux, paused: true)
    let mac = try running(keep, .macos)
    #expect(commands(keep).isEmpty)
    // macOS draws a submenu's own title as ever, so it is what is inside that has to be greyed.
    for machine in [paused, mac, nil] {
        let menu = NSHostingMenu(rootView: SendKeysMenu(library: keep.library, machine: machine))
        menu.update()
        let inner = try #require(menu.items.first?.submenu)
        inner.update()
        let chords = inner.items.filter { !$0.isSeparatorItem }
        #expect(!chords.isEmpty && chords.allSatisfy { !$0.isEnabled })
    }
}
