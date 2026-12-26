import AppKit
import Foundation
import SwiftUI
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

private struct PreviewUnderPalette: View {
    @Environment(Library.self) private var library
    var body: some View {
        ZStack {
            if let preview = library.previewing { LargePreview(preview: preview) }
            if library.showingPalette { CommandPalette() }
        }
    }
}

/// The palette opens over the large preview and takes the keyboard, which the preview has to take back.
@MainActor @Test func theArrowsWorkInThePreviewAfterThePaletteOverItCloses() async throws {
    let keep = try Keep("preview-focus")
    let a = Machine(name: "a", system: .linux, disk: "a.img"), b = Machine(name: "b", system: .linux, disk: "b.img")
    try keep.add(a)
    try keep.add(b)
    let library = keep.library
    library.stillLife = true
    let host = NSHostingView(rootView: PreviewUnderPalette().environment(library).frame(width: 900, height: 700))
    let window = NSWindow(contentRect: NSRect(x: -3000, y: -3000, width: 900, height: 700), styleMask: .titled,
                          backing: .buffered, defer: false)
    window.contentView = host
    func settle() async throws { try await Task.sleep(for: .milliseconds(700)) }
    func pressRight() {
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            window.sendEvent(NSEvent.keyEvent(
                with: type, location: .zero, modifierFlags: [.numericPad, .function], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: "\u{F703}",
                charactersIgnoringModifiers: "\u{F703}", isARepeat: false, keyCode: 124)!)
        }
    }
    library.preview(a.id, among: [a.id, b.id])
    try await settle()
    library.openPalette(from: window.firstResponder)
    try await settle()
    library.closePalette()
    // The keyboard is back in its own time, which on a busy Mac is not soon. Until then nothing takes the key.
    for _ in 0..<20 where library.previewing?.machine != b.id {
        try await settle()
        if !(window.firstResponder is NSText) { pressRight() }
    }
    #expect(library.previewing?.machine == b.id)
}
