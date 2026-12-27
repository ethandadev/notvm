import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures, in light and dark, of what is said of a machine in trouble. Drawn only when NOTVM_TROUBLE_SNAPSHOTS names
/// a folder to put them in. Drawn in the process, so glass and blur may be missing:
///
///     NOTVM_TROUBLE_SNAPSHOTS=/tmp/trouble swift test --filter troublePictures
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_TROUBLE_SNAPSHOTS"]?.isEmpty == false))
func troublePictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_TROUBLE_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)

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
    // A notice as it stands at the foot of the smallest window, 780 points wide, with 40 of padding on each side.
    func notice(_ news: GraphicsTrouble.Found) async throws -> NSView {
        let words = try #require(GraphicsTrouble.words(for: news, machine: "Debian"))
        let row = Notice(text: words, symbol: "exclamationmark.triangle",
                         actions: [.init(title: "Show Console") {}])
        let host = NSHostingView(rootView: NoticeRow(notice: row).padding(.horizontal, 40)
            .environment(\.stillFrame, true)
            .frame(width: 780, height: 100)
            .background(Color(nsColor: .windowBackgroundColor)))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 780, height: 100),
                              styleMask: .borderless, backing: .buffered, defer: false)
        window.contentView = host
        try await Task.sleep(for: .milliseconds(600))
        return host
    }
    // SwiftUI's alert cannot be drawn unshown, so this is AppKit's with the same words and buttons.
    func stopped(crash: Bool) -> NSAlert {
        let why = "The disk could not be written to."
        let words = Library.stopped("Debian", why: why, report: crash, thrownAway: false)
        let alert = NSAlert()
        alert.messageText = words.title
        alert.informativeText = words.message
        for title in ["Report a Bug…", crash ? "Show Crash Report" : "Open Log", "OK"] {
            alert.addButton(withTitle: title)
        }
        return alert
    }
    for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
        NSApplication.shared.appearance = NSAppearance(named: appearance)
        let pictures = [
            "one": GraphicsTrouble.Found(programs: ["plasmashell"]),
            "full": GraphicsTrouble.Found(full: true, programs: ["plasmashell", "kwin_wayland", "firefox"]),
            "five": GraphicsTrouble.Found(
                full: true, programs: ["plasmashell", "kwin_wayland", "firefox", "Xwayland", "konsole"]),
        ]
        for (name, news) in pictures {
            try draw(try await notice(news), "notice-\(name)-\(mode).png", appearance)
        }
        for crash in [false, true] {
            let alert = stopped(crash: crash)
            alert.window.appearance = NSAppearance(named: appearance)
            alert.layout()
            let name = "alert-\(crash ? "crash" : "log")-\(mode).png"
            try draw(try #require(alert.window.contentView), name, appearance)
        }
    }
    NSApplication.shared.appearance = nil
}
