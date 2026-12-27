import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// The notices of Copy Text from the Screen and of the timed screenshot, in light and dark. Drawn only when
/// NOTVM_SCREEN_SNAPSHOTS names a folder to put them in. Drawn in the process, where glass is not drawn, so in the
/// opaque form it has in pictures of the app:
///
///     NOTVM_SCREEN_SNAPSHOTS=/tmp/screen swift test --filter screenPictures
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_SCREEN_SNAPSHOTS"]?.isEmpty == false))
func screenPictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_SCREEN_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let keep = try Keep("screen-pictures")
    let machine = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    keep.library.stillLife = true

    /// Only the notice asked for: the others among the window's are other tests', which are not to lose theirs.
    func draw(_ notice: Notice, _ name: String) async throws {
        for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
            let host = NSHostingView(rootView: NoticeRow(notice: notice).environment(\.stillFrame, true)
                .frame(width: 700, height: 90)
                .background(Color(nsColor: .windowBackgroundColor)))
            host.appearance = NSAppearance(named: appearance)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 700, height: 90),
                                  styleMask: .borderless, backing: .buffered, defer: false)
            window.appearance = host.appearance
            window.contentView = host
            try await Task.sleep(for: .milliseconds(600))
            try ActionPictures.write(host, to: out.appendingPathComponent("\(name)-\(mode).png"))
        }
    }

    let link = URL(string: "https://example.com/a")
    var notice = Notice(text: ScreenText.said(of: .init(text: "one two three", link: link)), symbol: "text.viewfinder")
    notice.actions = [.init(title: "Open Link") {}, .init(title: "Copy Link") {}]
    try await draw(notice, "notice-link")
    try await draw(Notice(text: ScreenText.said(of: .init(text: "one two three")), symbol: "text.viewfinder"),
                   "notice-text")
    TimedScreenshots.shared.take(of: machine.id, in: keep.library, after: .seconds(600))
    defer { TimedScreenshots.shared.cancel(machine.id) }
    let countdown = try #require(Notices.shared.items.last { $0.symbol == "timer" && $0.text.contains(machine.name) })
    try await draw(countdown, "notice-countdown")
}
