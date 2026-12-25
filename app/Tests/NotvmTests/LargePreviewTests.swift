import AppKit
import Foundation
import Testing

@testable import Notvm

@MainActor @Test func theArrowsGoRoundTheListThePreviewWasOpenedFrom() throws {
    let keep = try Keep("look")
    var machines: [Machine] = []
    for name in ["a", "b", "c"] {
        machines.append(try keep.add(Machine(name: name, system: .linux, disk: try keep.file("\(name).img").path)))
    }
    let library = keep.library
    var pinned = machines[2]
    pinned.pinned = true
    library.update(pinned)

    library.preview(machines[0].id)
    // As the sidebar lists them: the pinned one first.
    #expect(library.previewing?.order == [machines[2].id, machines[0].id, machines[1].id])
    library.movePreview(1)
    #expect(library.previewing?.machine == machines[1].id)
    library.movePreview(1)
    #expect(library.previewing?.machine == machines[2].id)
    library.movePreview(-1)
    #expect(library.previewing?.machine == machines[1].id)
    library.closePreview()
    #expect(library.previewing == nil)

    // One that has been removed is passed over.
    let order = machines.map(\.id)
    let preview = Preview(machine: machines[0].id, order: order)
    #expect(preview.moved(1, having: [machines[0].id, machines[2].id]).machine == machines[2].id)

    library.showingPalette = true
    library.preview(machines[1].id, among: order)
    #expect(!library.showingPalette)
    #expect(library.previewing?.order == order)
}

@Test func aPictureTakenOfOneMachineIsNotShownForAnother() {
    let (first, second) = (UUID(), UUID())
    let picture = NSImage(size: NSSize(width: 4, height: 4))
    let frame = LiveFrame(machine: first, picture: picture)
    #expect(frame.picture(of: first) === picture)
    #expect(frame.picture(of: second) == nil)
}

@MainActor @Test func theMachineMenuActsOnTheMachineThePreviewShows() throws {
    let keep = try Keep("target")
    let first = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let second = try keep.add(Machine(name: "b", system: .linux, disk: try keep.file("b.img").path))
    let library = keep.library
    library.page = .machine(first.id)
    #expect(library.commandTarget?.id == first.id)
    library.preview(first.id)
    library.movePreview(1)
    #expect(library.commandTarget?.id == second.id)
    // The palette names the menu's shortcuts for the same machine.
    let windows = PaletteCommand.all(in: library, hooks: PaletteCommand.Hooks()).filter { $0.shortcut == "⌘S" }
    #expect(!windows.isEmpty)
    #expect(windows.allSatisfy { $0.id.hasSuffix(second.id.uuidString) })
    library.closePreview()
    #expect(library.commandTarget?.id == first.id)
}

@MainActor @Test func nothingIsTakenForAPreviewWhoseWindowCannotBeSeen() async throws {
    let keep = try Keep("unseen-look")
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    var asked = 0
    keep.library.control = { _, _, _ in asked += 1; return "ok" }
    keep.library.mainWindowShown = { false }
    let file = keep.folder.appendingPathComponent("look.png")
    #expect(await keep.library.look(at: machine, into: file) == nil)
    #expect(asked == 0)
    keep.library.mainWindowShown = { true }
    _ = await keep.library.look(at: machine, into: file)
    #expect(asked == 1)
}

@MainActor @Test func goingSomewhereClosesThePreview() throws {
    let keep = try Keep("gone-to")
    let first = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    library.page = .overview
    library.preview(first.id)
    library.page = .machine(first.id)
    #expect(library.previewing == nil)
    // Also to the page that is already behind it.
    library.preview(first.id)
    PaletteCommand.all(in: library, hooks: PaletteCommand.Hooks()).first { $0.id == "open \(first.id)" }?.run()
    #expect(library.previewing == nil)
}
