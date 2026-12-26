import Foundation
import SwiftUI
import Testing

@testable import Notvm

@Test func theWindowIsPutAwayOnlyForALoginLaunchThatChoseIt() throws {
    let suite = "notvm-test-start-in-menu-bar-\(UUID().uuidString)"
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
    let suite = "notvm-test-startup-picture-\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    defaults.set(SettingsView.Pane.general.rawValue, forKey: Settings.pane)
    try await ActionPictures.draw(SettingsView().environment(keep.library).defaultAppStorage(defaults),
                                  width: 480, height: 600, name: "settings-startup")
}

/// With the window put away at login, its own view never appears to say how to open it.
@MainActor @Test func theMenuBarItemCanBringTheWindowBack() async throws {
    let keep = try Keep("menu-bar-icon")
    #expect(keep.library.showMainWindow == nil)
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 60, height: 30), styleMask: .borderless,
                          backing: .buffered, defer: false)
    window.contentView = NSHostingView(rootView: MenuBarIcon(library: keep.library))
    for _ in 0..<200 where keep.library.showMainWindow == nil { try await Task.sleep(for: .milliseconds(10)) }
    #expect(keep.library.showMainWindow != nil)
}
