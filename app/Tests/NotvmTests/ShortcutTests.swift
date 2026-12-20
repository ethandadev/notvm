import Foundation
import Testing

@testable import Notvm

/// The repository's own documentation of the keys, which the sheet must not drift from.
private func documentedKeys() throws -> [[String]] {
    let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent()
    let text = try String(contentsOf: root.appendingPathComponent("docs/command-line.md"), encoding: .utf8)
    // The table that opens with "| Keys | What they do |".
    let table = text.components(separatedBy: "| Keys | What they do |")[1].split(separator: "\n").dropFirst(1)
    return table.prefix { $0.hasPrefix("|") }.map { row in
        row.split(separator: "|").first!.trimmingCharacters(in: .whitespaces).split(separator: "+").map(String.init)
    }
}

@Test func theSheetHasTheKeysTheDocumentationHas() throws {
    let documented = try documentedKeys()
    #expect(documented.count >= 4)
    #expect(Cheatsheet.inTheWindow.map(\.keys) == documented)
}

@Test func everyChordOnTheSheetIsOnceAndHasWords() {
    for commandAsControl in [false, true] {
        for group in Cheatsheet.groups(commandAsControl: commandAsControl) {
            #expect(!group.rows.isEmpty)
            #expect(Set(group.rows.map(\.id)).count == group.rows.count, "\(group.title)")
            for row in group.rows { #expect(!row.what.isEmpty && !row.glyphs.isEmpty) }
        }
    }
    #expect(Cheatsheet.groups(commandAsControl: true)[0].rows.count == Cheatsheet.groups(commandAsControl: false)[0].rows.count + 1)
    #expect(Cheatsheet.inTheWindow[1].glyphs == "⌃⌘F")
    // Immersive mode's chords are those the machine has, not only the standard ones.
    var choices = ImmersiveChoices()
    choices.shortcuts = ["pause": "cmd+option+x"]
    let rows = Cheatsheet.immersive(choices)
    #expect(rows.count == 3 && rows[1].keys == ["⌥⌘X"] && rows[0].keys == ["⌃⌥↩"])
}

@Test func theScreenSizesFitTheDisplayAndTheScreenTakesThem() {
    let host = ScreenSize(width: 3024, height: 1964)
    let presets = ScreenPreset.presets(host: host)
    #expect(presets.first?.size == ScreenSize(width: 3024, height: 1964))
    #expect(Set(presets.map(\.id)).count == presets.count)
    for preset in presets {
        // What `ctl resize` takes: a width of whole eights and an even height, no larger than the display.
        #expect(preset.size.width % 8 == 0 && preset.size.height % 2 == 0, "\(preset.title)")
        #expect(preset.size.width <= host.width && preset.size.height <= host.height)
    }
    #expect(presets.contains { $0.size == ScreenSize(width: 1920, height: 1080) })
    #expect(presets.contains { $0.size == ScreenSize(width: 1512, height: 982) })
    // A small display is not offered what does not fit it, and an unknown one gets the common sizes.
    let small = ScreenPreset.presets(host: ScreenSize(width: 1440, height: 900))
    #expect(!small.contains { $0.size.width > 1440 })
    #expect(small.first?.size == ScreenSize(width: 1440, height: 900))
    #expect(ScreenPreset.presets(host: nil).count == 6)
    #expect(ScreenPreset.aligned(1001, 601) == ScreenSize(width: 1000, height: 600))
}

@Test func theSheetHasTheMenuShortcutsOfTheApp() {
    let app = Cheatsheet.inTheApp
    for keys in [["Command", "S"], ["Command", "D"], ["Command", "E"], ["Command", "F"], ["Shift", "Command", "S"],
                 ["Shift", "Command", "R"], ["F2"], ["Return"]] {
        #expect(app.contains { $0.keys == keys }, "\(keys)")
    }
    #expect(app.first { $0.keys == ["Return"] }?.glyphs == "↩")
    #expect(app.first { $0.keys == ["Shift", "Command", "R"] }?.glyphs == "⇧⌘R")
}

@Test func aChordIsToldApartIntoItsKeys() {
    #expect(Cheatsheet.Row(keys: ["Control", "Command", "F"], what: "x").caps == ["⌃", "⌘", "F"])
    #expect(Cheatsheet.Row(keys: ["⌃⌥P"], what: "x").caps == ["⌃", "⌥", "P"])
    #expect(Cheatsheet.Row(keys: ["F2"], what: "x").caps == ["F2"])
    #expect(Cheatsheet.Row(keys: ["Command", "1…6"], what: "x").glyphs == "⌘1…6")
}
