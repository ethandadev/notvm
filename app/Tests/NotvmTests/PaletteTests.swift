import Foundation
import SwiftUI
import AppKit
import Testing

@testable import Notvm

private let titles = ["Start Arch Linux", "Start Windows 11", "New Machine", "Wi-Fi", "Arch Linux"]

private func found(_ query: String) -> [String] {
    PaletteSearch.matches(query, in: titles).map { titles[$0] }
}

@Test func anEmptyQueryListsEverythingInOrder() {
    #expect(found("") == titles)
    #expect(found("   ") == titles)
}

@Test func everyWordOfAQueryMustBeThere() {
    #expect(found("start win") == ["Start Windows 11"])
    #expect(found("win start") == ["Start Windows 11"])
    #expect(found("start mac") == [])
}

@Test func whatBeginsWithTheQueryComesFirst() {
    #expect(found("arch") == ["Arch Linux", "Start Arch Linux"])
}

@Test func initialsFindATitle() {
    #expect(found("nm") == ["New Machine"])
    #expect(found("sal") == ["Start Arch Linux"])
}

@Test func caseAndPunctuationDoNotMatter() {
    #expect(found("WIFI") == ["Wi-Fi"])
}

@Test func theResultCountIsInflectedNotShownAsMarkdown() {
    #expect(String(PaletteSearch.resultCount(1).characters) == "1 result")
    #expect(String(PaletteSearch.resultCount(3).characters) == "3 results")
}

/// What the palette offers for the machine `machine` of `library`, by verb.
@MainActor private func verbs(of machine: Machine, in library: Library, query: String = "a") -> Set<String> {
    let all = PaletteCommand.all(in: library, hooks: .init())
    let listed = query.isEmpty ? PaletteCommand.shown(all, for: "") : all
    return Set(listed.compactMap { command in
        let words = command.id.split(separator: " ")
        guard words.last.map(String.init) == machine.id.uuidString, !testedByThemselves.contains(String(words[0])) else {
            return nil
        }
        return String(words[0])
    })
}

/// Verbs that have files and tests of their own.
private let testedByThemselves: Set<String> = ["keys", "top", "copy-text", "timed-screenshot", "send-copied", "copy-settings",
                                                 "paste-settings"]

private let always: Set<String> = ["open", "look", "pin", "rename", "disk", "console"]

@MainActor @Test func thePaletteOffersOnlyWhatAMachineCanDoNow() throws {
    let keep = try Keep("palette")
    var linux = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    linux.advanced.forward = "2222:22"
    try keep.add(linux)
    let mac = try keep.add(Machine(name: "Mac", system: .macos, disk: try keep.file("m.img").path))
    var template = Machine(name: "Base", system: .linux, disk: try keep.file("b.img").path)
    template.template = true
    try keep.add(template)
    let library = keep.library

    // Off: nothing that goes into a machine.
    #expect(verbs(of: linux, in: library) == always.union(
        ["start", "duplicate", "snapshot", "restore", "export", "snapshots", "ssh"]))
    #expect(verbs(of: mac, in: library) == always.union(["start", "duplicate", "export"]))
    #expect(verbs(of: template, in: library) == always.union(["from-template", "export", "snapshots"]))

    // Running: no restoring or exporting.
    let size = "size"
    library.apply([linux.id: try #require(Control.Status("running 4242 \(linux.disk)")),
                   mac.id: try #require(Control.Status("running 4243 \(mac.disk)"))])
    let running = always.union(["window", "pause", "suspend", "shutdown", "restart", "float", "stop", "immersive", "send", "type", "cad",
                                size, "screenshot", "save-screenshot", "record", "record-sound", "open-ssh", "ssh",
                                "snapshots"])
    #expect(verbs(of: linux, in: library) == running)
    #expect(verbs(of: mac, in: library) == always.union(["window", "shutdown", "restart", "stop"]))

    // Paused: nothing is typed or sent into it, and no film is begun.
    library.apply([linux.id: try #require(Control.Status("paused 4242 \(linux.disk)")),
                   mac.id: try #require(Control.Status("running 4243 \(mac.disk)"))])
    #expect(verbs(of: linux, in: library) == running.subtracting(
        ["restart", "immersive", "send", "type", "cad", size, "record", "record-sound"]))

    // With nothing typed, the less common are left out, and typing finds them.
    let common = verbs(of: linux, in: library, query: "")
    #expect(!common.contains("console"))
    library.apply([linux.id: try #require(Control.Status("running 4242 \(linux.disk)")),
                   mac.id: try #require(Control.Status("running 4243 \(mac.disk)"))])
    #expect(verbs(of: linux, in: library, query: "")
        == running.subtracting(["type", "cad", size, "record-sound", "console", "look"]))
    let all = PaletteCommand.all(in: library, hooks: .init())
    let bare = PaletteCommand.shown(all, for: " ").map(\.id)
    #expect(bare.contains("shortcuts") && !bare.contains("documentation") && !bare.contains("updates"))
    #expect(PaletteCommand.shown(all, for: "documentation").map(\.id) == ["documentation"])
    #expect(PaletteCommand.shown(all, for: "control alt delete").map(\.id) == ["cad \(linux.id)"])
    // No two commands go by one name, which the list is told apart by.
    #expect(Set(all.map(\.id)).count == all.count)
}

/// The palette over a running machine, in light and dark. Drawn only when NOTVM_ACTION_SNAPSHOTS names a folder. Drawn
/// in the process, so the glass may be missing.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]?.isEmpty == false))
func palettePictures() async throws {
    let keep = try Keep("palette-picture")
    let machine = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    keep.library.stillLife = true
    keep.library.pose(machine.id, .init(running: true))
    keep.library.page = .machine(machine.id)
    for (words, name) in [("", "palette"), ("screen size", "palette-sizes")] {
        keep.library.asked = .palette(words)
        try await ActionPictures.draw(CommandPalette().environment(keep.library).environment(\.stillFrame, true), width: 700, height: 500, name: name)
    }
}

private final class Holder: NSView {
    override var acceptsFirstResponder: Bool { true }
}

/// Lets what was put on the main queue run.
@MainActor private func settle() async {
    await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
        DispatchQueue.main.async { done.resume() }
    }
}

@MainActor @Test func closingThePaletteGivesTheKeyboardBackUnlessItWentElsewhere() async throws {
    let keep = try Keep("palette-keys")
    let library = keep.library
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 100, height: 100), styleMask: [.titled],
                          backing: .buffered, defer: true)
    window.isReleasedWhenClosed = false
    let (list, field) = (Holder(), Holder())
    window.contentView?.addSubview(list)
    window.contentView?.addSubview(field)

    #expect(window.makeFirstResponder(list))
    library.openPalette(from: window.firstResponder)
    #expect(window.makeFirstResponder(field))
    library.closePalette()
    await settle()
    #expect(window.firstResponder === list)
    #expect(library.keyboardWasAt == nil)

    // Gone to another page from the palette: the keyboard is left where it is.
    library.openPalette(from: window.firstResponder)
    #expect(window.makeFirstResponder(field))
    library.closePalette()
    library.page = .installers
    await settle()
    #expect(window.firstResponder === field)
    #expect(library.keyboardWasAt == nil)

    // With the large preview opened from it, the preview has it to give back.
    #expect(window.makeFirstResponder(list))
    library.openPalette(from: window.firstResponder)
    library.closePalette()
    library.preview(UUID())
    #expect(window.makeFirstResponder(field))
    await settle()
    #expect(library.keyboardWasAt === list)
    library.closePreview()
    await settle()
    #expect(window.firstResponder === list)
}

@MainActor @Test func noTwoThingsTheMacOffersOfOneMachineShareASymbol() throws {
    let keep = try Keep("palette-symbols")
    var linux = Machine(name: "Debian", system: .windows, disk: try keep.file("a.img").path)
    linux.advanced.forward = "2222:22"
    try keep.add(linux)
    for running in [false, true] {
        keep.library.running = running ? [linux.id] : []
        let symbols = PaletteCommand.all(in: keep.library, hooks: .init())
            // The screen sizes are one thing said several ways, as the keys to send are, and going to a machine shows
            // its system.
            .filter { command in !["size ", "keys ", "open "].contains { command.id.hasPrefix($0) } }
            .map(\.symbol)
        // Wi-Fi's and Bluetooth's, Suspend's and the rest are each their own.
        #expect(Set(symbols).count == symbols.count, "\(symbols.sorted())")
        for symbol in symbols {
            #expect(NSImage(systemSymbolName: symbol, accessibilityDescription: nil) != nil, "\(symbol)")
        }
    }
}
