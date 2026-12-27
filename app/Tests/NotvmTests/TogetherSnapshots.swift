import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures, in light and dark, of the General settings with the switch for keeping the Mac awake off, and on with the
/// one under it. Drawn only when NOTVM_TOGETHER_SNAPSHOTS names a folder to put them in. Drawn in the process, so glass
/// and blur may be missing:
///
///     NOTVM_TOGETHER_SNAPSHOTS=/tmp/together swift test --filter togetherPictures
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_TOGETHER_SNAPSHOTS"]?.isEmpty == false))
func togetherPictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_TOGETHER_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let keep = try Keep("together-pictures")
    keep.library.stillLife = true
    let store = MemoryDefaults()
    store.set(SettingsView.Pane.general.rawValue, forKey: Settings.pane)

    for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
        NSApplication.shared.appearance = NSAppearance(named: appearance)
        for (on, state) in [(false, "off"), (true, "on")] {
            store.set(on, forKey: Settings.keepAwake)
            store.set(on, forKey: Settings.keepAwakePluggedIn)
            let host = NSHostingView(rootView: SettingsView().environment(keep.library).defaultAppStorage(store)
                .background(Color(nsColor: .windowBackgroundColor)))
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 600), styleMask: .borderless,
                                  backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: appearance)
            window.contentView = host
            try await Task.sleep(for: .seconds(1))
            host.layoutSubtreeIfNeeded()
            let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: picture)
            try #require(picture.representation(using: .png, properties: [:]))
                .write(to: out.appendingPathComponent("settings-\(state)-\(mode).png"))
        }
    }
    NSApplication.shared.appearance = nil
}
