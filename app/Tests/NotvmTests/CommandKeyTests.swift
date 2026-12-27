import Foundation
import SwiftUI
import Testing

@testable import Notvm

@Test func theOldSwitchIsControlAndANewChoiceGoesBeforeIt() {
    #expect(CommandKey.chosen("", switchedToControl: false) == .meta)
    #expect(CommandKey.chosen("", switchedToControl: true) == .control)
    #expect(CommandKey.chosen("super", switchedToControl: true) == .meta)
    #expect(CommandKey.chosen("auto", switchedToControl: false) == .auto)
    // A choice of a later version reads as if none had been made.
    #expect(CommandKey.chosen("hyper", switchedToControl: true) == .control)
}

@Test func eachWayIsAskedOfTheEngineByItsName() {
    #expect(CommandKey.allCases.map(\.options) == [
        [], ["--command-as-control"], ["--command-key", "alt"], ["--command-key", "auto"],
    ])
    #expect(CommandKey.allCases.map(\.rawValue) == ["super", "control", "alt", "auto"])
}

@Test func theSheetNamesTheKeysOfEachWay() {
    func added(_ way: CommandKey) -> [Cheatsheet.Row] {
        Array(Cheatsheet.groups(commandKey: way)[0].rows.dropFirst(Cheatsheet.inTheWindow.count))
    }
    #expect(added(.meta).map(\.keys) == [["Command"]])
    #expect(added(.control).map(\.keys) == [["Command", "C"], ["Control"]])
    #expect(added(.alt).map(\.keys) == [["Command"], ["Option"]])
    #expect(added(.auto).map(\.keys) == [["Command", "C"], ["Command"], ["Control"]])
}

/// The setting and the shortcut sheet, in light and dark. Drawn only when NOTVM_ACTION_SNAPSHOTS names a folder.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]?.isEmpty == false))
func commandKeyPictures() async throws {
    let keep = try Keep("command-key")
    let defaults = MemoryDefaults()
    defaults.set(SettingsView.Pane.keyboard.rawValue, forKey: Settings.pane)
    defaults.set(CommandKey.auto.rawValue, forKey: CommandKey.setting)
    try await ActionPictures.draw(SettingsView().environment(keep.library).defaultAppStorage(defaults),
                                  width: 480, height: 420, name: "settings-command-key")
    try await ActionPictures.draw(ShortcutSheet(library: keep.library).defaultAppStorage(defaults),
                                  width: 460, height: 640, name: "shortcuts-command-key")
}
