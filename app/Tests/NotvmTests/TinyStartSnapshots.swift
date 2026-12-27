import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures, in light and dark, of what Safe Start, a refused setting and the new switch look like. Drawn only when
/// NOTVM_START_SNAPSHOTS names a folder to put them in, in the process and with no window shown.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_START_SNAPSHOTS"]?.isEmpty == false))
func tinyStartPictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_START_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let keep = try Keep("start-pictures")
    keep.library.stillLife = true
    let machine = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    keep.library.noteLaunch(of: machine.safelyStarted)
    keep.library.running = [machine.id]

    func draw(_ view: NSView, _ name: String, _ appearance: NSAppearance.Name) throws {
        view.appearance = NSAppearance(named: appearance)
        view.layoutSubtreeIfNeeded()
        let picture = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: picture)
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
    func host(_ view: some View, _ height: CGFloat, _ appearance: NSAppearance.Name) async throws -> NSView {
        let host = NSHostingView(rootView: view.environment(keep.library).environment(\.stillFrame, true)
            .frame(width: 560, height: height))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 560, height: height), styleMask: .borderless,
                              backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: appearance)
        window.contentView = host
        try await Task.sleep(for: .milliseconds(400))
        return host
    }
    for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
        NSApplication.shared.appearance = NSAppearance(named: appearance)
        try draw(try await host(SafeStartNote(machine: machine), 80, appearance), "note-\(mode).png", appearance)
        try draw(try await host(Form { Section("Startup") { StartAgainToggle() } }.formStyle(.grouped), 140, appearance),
                 "switch-\(mode).png", appearance)
        // SwiftUI's alert cannot be drawn unshown, so this is AppKit's with the same words and buttons.
        let alert = NSAlert()
        alert.messageText = "Cannot start “Debian”"
        alert.informativeText = "Resolution: 3456 × 2234 is not a size this machine can start with."
        for title in ["Open Display Settings", "Safe Start", "Report a Bug…", "OK"] { alert.addButton(withTitle: title) }
        alert.window.appearance = NSAppearance(named: appearance)
        alert.layout()
        try draw(try #require(alert.window.contentView), "alert-\(mode).png", appearance)
    }
    NSApplication.shared.appearance = nil
}
