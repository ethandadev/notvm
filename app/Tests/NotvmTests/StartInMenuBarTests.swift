import Foundation
import SwiftUI
import Testing

@testable import Notvm

@Test func theWindowIsPutAwayOnlyForALoginLaunchThatChoseIt() throws {
    let suite = "notvm-test-start-in-menu-bar"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defaults.removePersistentDomain(forName: suite)
    defer { defaults.removePersistentDomain(forName: suite) }
    func starts(atLogin: Bool = true) -> Bool { AppDelegate.startsInMenuBar(atLogin: atLogin, defaults: defaults) }

    defaults.set(true, forKey: Settings.onboarded)
    #expect(!starts())
    defaults.set(true, forKey: Settings.startInMenuBar)
    #expect(starts())
    #expect(!starts(atLogin: false))
    // With no menu bar item there would be nothing to open it from.
    defaults.set(false, forKey: Settings.menuBar)
    #expect(!starts())
    defaults.set(true, forKey: Settings.menuBar)
    defaults.set(false, forKey: Settings.onboarded)
    #expect(!starts())
    Settings.reset(in: defaults)
    #expect(defaults.object(forKey: Settings.startInMenuBar) == nil)
}

/// The General settings, in light and dark. Drawn only when NOTVM_ACTION_SNAPSHOTS names a folder.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]?.isEmpty == false))
func startupSettingsPictures() async throws {
    let keep = try Keep("startup-settings")
    let suite = "notvm-test-startup-picture"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    defaults.set(SettingsView.Pane.general.rawValue, forKey: Settings.pane)
    try await ActionPictures.draw(SettingsView().environment(keep.library).defaultAppStorage(defaults),
                                  width: 480, height: 600, name: "settings-startup")
}
