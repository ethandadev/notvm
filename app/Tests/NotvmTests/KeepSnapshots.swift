import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures, in light and dark, of what is shown so that nothing gets lost. Drawn only when NOTVM_KEEP_SNAPSHOTS names a
/// folder to put them in. Drawn in the process, so glass and blur may be missing:
///
///     NOTVM_KEEP_SNAPSHOTS=/tmp/keep swift test --filter keepingPictures
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_KEEP_SNAPSHOTS"]?.isEmpty == false))
func keepingPictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_KEEP_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let keep = try Keep("pictures")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    machine.secondDisk = try keep.file("Debian data.ndisk", in: keep.disks).path
    var other = Machine(name: "Debian copy", system: .linux, disk: try keep.file("b.img", in: keep.disks).path)
    other.secondDisk = machine.secondDisk
    try keep.add(machine)
    try keep.add(other)
    keep.library.stillLife = true
    keep.library.scheduledFailures[machine.id] = "Could not save the snapshot: no space left on the disk."
    let text = "Made “Debian copy” without its second disk, which is outside notvm’s library"
    Notices.shared.post(text, symbol: "exclamationmark.triangle", lasting: .seconds(60))

    func draw(_ view: NSView, _ name: String, _ appearance: NSAppearance.Name) throws {
        view.appearance = NSAppearance(named: appearance)
        view.layoutSubtreeIfNeeded()
        let picture = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: picture)
        // On the window's color: an alert's own backing is a material, which is not drawn here.
        let backed = NSImage(size: view.bounds.size, flipped: false) { bounds in
            view.effectiveAppearance.performAsCurrentDrawingAppearance {
                NSColor.windowBackgroundColor.setFill()
                bounds.fill()
            }
            return picture.draw(in: bounds, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true,
                                hints: nil)
        }
        let flat = try #require(backed.tiffRepresentation.flatMap(NSBitmapImageRep.init(data:)))
        try #require(flat.representation(using: .png, properties: [:])).write(to: out.appendingPathComponent(name))
    }
    func hosted(_ view: some View, _ width: CGFloat, _ height: CGFloat) async throws -> NSView {
        let host = NSHostingView(rootView: view.environment(keep.library)
            .frame(width: width, height: height, alignment: .top)
            .background(Color(nsColor: .windowBackgroundColor)))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                              styleMask: .borderless, backing: .buffered, defer: false)
        window.contentView = host
        try await Task.sleep(for: .milliseconds(600))
        return host
    }
    for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
        NSApplication.shared.appearance = NSAppearance(named: appearance)
        try draw(try await hosted(HealthStrip(machine: machine), 640, 70), "banner-\(mode).png", appearance)
        try draw(try await hosted(WorkingNotes(), 640, 90), "notice-\(mode).png", appearance)
        try draw(try await hosted(MachineView(machine: machine).environment(\.stillFrame, true), 700, 1800), "page-\(mode).png", appearance)
        let alerts = [
            "export": Library.exportAlert([
                "The saved state is not included. The machine will start as if its power had been cut.",
                "The second disk at /Volumes/Work/data.img is not included.",
                "This machine uses its own hardware names. The copy may see different hardware.",
            ]),
            "quit": AppDelegate.suspendingAlert(),
        ]
        for (name, alert) in alerts {
            alert.window.appearance = NSAppearance(named: appearance)
            alert.layout()
            let view = try #require(alert.window.contentView)
            try draw(view, "alert-\(name)-\(mode).png", appearance)
        }
    }
    NSApplication.shared.appearance = nil
}
