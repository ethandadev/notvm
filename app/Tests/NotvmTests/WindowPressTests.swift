import AppKit
import Testing

/// Notes the events sent to it.
private final class NotingWindow: NSWindow {
    var seen: [String] = []
    override func sendEvent(_ event: NSEvent) {
        seen.append(event.type == .leftMouseDown ? "down" : event.type == .leftMouseUp ? "up" : "\(event.type)")
    }
}

/// The other tests share the main thread with a click and may keep it for seconds. None gets it between the press and
/// the release, or the button is held down that long, and one that repeats counts on.
@MainActor
@Test func nothingComesBetweenAPressAndItsRelease() async throws {
    let window = NotingWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.borderless],
                              backing: .buffered, defer: true)
    window.isReleasedWhenClosed = false
    let other = Task { @MainActor in window.seen.append("other") }
    try await window.click(at: NSPoint(x: 100, y: 50))
    await other.value
    #expect(window.seen == ["down", "up", "other"])
}
