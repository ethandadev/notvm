import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// The nine tools that were a row under a running machine's name: two are toolbar buttons, the rest are in More.
@MainActor
@Test func theMoreMenuNamesTheToolsThatAreNotButtons() throws {
    let keep = try Keep("tools")
    keep.library.stillLife = true
    var machine = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    keep.library.pose(machine.id, .init(running: true))

    func titles() -> [String] {
        let menu = NSHostingMenu(rootView: MachineToolsItems(library: keep.library, machine: machine))
        menu.update()
        return menu.items.filter { !$0.isSeparatorItem }.map(\.title)
    }

    let always = ["Type Clipboard into Machine", "Send What You Copied", "Send Control-Alt-Delete", "Send Keys", "Float Small Window",
                  "Keep on Top", "Freeze Live Screen", "Save Screenshot…", "Record the Screen…", "Record the Screen with Sound…", "Shut Down Later", "Fork…"]
    #expect(titles() == always + ["Set Up SSH…"])
    machine.advanced.forward = "2222:22"
    #expect(titles() == always + ["Copy ssh Command", "Open ssh in Terminal"])
}
