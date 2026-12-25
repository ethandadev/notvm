import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures of panels, warnings and pickers in light and dark, with and without Increase Contrast, which is set on the
/// pictured view alone: nothing of the Mac's settings is touched. Drawn only when NOTVM_FLOW_SNAPSHOTS
/// names a folder to put them in. Drawn in the process, so glass and blur do not show:
///
///     NOTVM_FLOW_SNAPSHOTS=/tmp/flow swift test --filter flowPictures
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_FLOW_SNAPSHOTS"]?.isEmpty == false))
func flowPictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_FLOW_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let keep = try Keep("flow")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    machine.tags = ["work", "testing"]
    try keep.add(machine)
    keep.library.stillLife = true
    keep.library.scheduledFailures[machine.id] = "Could not save the snapshot: no space left on the disk."

    func draw(_ view: some View, _ name: String, _ width: CGFloat, _ height: CGFloat) async throws {
        for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark"),
                                   (.accessibilityHighContrastAqua, "light-contrast"),
                                   (.accessibilityHighContrastDarkAqua, "dark-contrast")] {
            // An appearance alone does not tell SwiftUI of the contrast; its own environment does.
            let host = NSHostingView(rootView: view.environment(keep.library)
                .environment(\._colorSchemeContrast, mode.hasSuffix("contrast") ? .increased : .standard)
                .frame(width: width, height: height, alignment: .top)
                .background(Color(nsColor: .windowBackgroundColor)))
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                                  styleMask: .borderless, backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: appearance)
            window.contentView = host
            try await Task.sleep(for: .milliseconds(600))
            host.layoutSubtreeIfNeeded()
            let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: picture)
            try #require(picture.representation(using: .png, properties: [:]))
                .write(to: out.appendingPathComponent("\(name)-\(mode).png"))
        }
    }
    // As wide as the detail column of a window at its narrowest.
    try await draw(MachineView(machine: machine).environment(\.stillFrame, true), "page", 560, 900)
    try await draw(OverviewView(), "overview", 640, 400)
    Notices.shared.post("Command copied", symbol: "doc.on.doc")
    keep.library.beginWorking("Exporting “Debian”…")
    try await draw(WorkingNotes().environment(\.stillFrame, true), "notices", 420, 140)
    try await draw(VStack(alignment: .leading, spacing: 12) {
        IntelWarning(get: {})
        WarningLabel(text: "Could not reach the server.", failed: true).font(.caption)
    }.padding(), "warning", 420, 140)
}

/// The timeline's Actions menus, under cards with and without a date.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_FLOW_SNAPSHOTS"]?.isEmpty == false))
func flowTimelinePictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_FLOW_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let view = SnapshotTimeline(names: ["before-upgrade", "2026-01-02-maple"],
                                dates: ["2026-01-02-maple": .now.addingTimeInterval(-7200)], pictures: [:],
                                restored: nil, locked: false, restore: { _ in }, delete: { _ in })
    for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
        let host = NSHostingView(rootView: view.padding().frame(width: 320, height: 160, alignment: .topLeading)
            .background(Color(nsColor: .windowBackgroundColor)))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 160), styleMask: .borderless,
                              backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: appearance)
        window.contentView = host
        try await Task.sleep(for: .milliseconds(600))
        host.layoutSubtreeIfNeeded()
        let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        try #require(picture.representation(using: .png, properties: [:]))
            .write(to: out.appendingPathComponent("timeline-\(mode).png"))
    }
}

/// The shortcuts window where there is room for all of its height, and where there is not.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_FLOW_SNAPSHOTS"]?.isEmpty == false))
func flowShortcutSheetHeights() throws {
    let keep = try Keep("shortcuts")
    let host = NSHostingView(rootView: ShortcutSheet(library: keep.library))
    func height(offered: CGFloat) -> CGFloat {
        NSHostingController(rootView: ShortcutSheet(library: keep.library))
            .sizeThatFits(in: CGSize(width: 1000, height: offered)).height
    }
    #expect(host.fittingSize.height == 640)
    #expect(height(offered: 2000) == 640)
    #expect(height(offered: 560) == 560)
}
