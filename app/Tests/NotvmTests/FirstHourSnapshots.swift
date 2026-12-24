import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures of what a new user sees between the download and a working machine, in light and dark. They are drawn only
/// when NOTVM_FIRSTHOUR_SNAPSHOTS names a folder, without a window on the screen, so glass and blur do not show as they
/// would:
///
///     NOTVM_FIRSTHOUR_SNAPSHOTS=/tmp/first swift test --filter FirstHourSnapshots
@MainActor
@Suite(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_FIRSTHOUR_SNAPSHOTS"]?.isEmpty == false), .serialized)
struct FirstHourSnapshots {
    private func draw(_ name: String, width: CGFloat, height: CGFloat, _ view: some View) async throws {
        let folder = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_FIRSTHOUR_SNAPSHOTS"] ?? "")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for scheme in [ColorScheme.light, .dark] {
            let hosting = NSHostingView(rootView: view
                .frame(width: width, height: height)
                .background(Color(nsColor: .windowBackgroundColor))
                .environment(\.colorScheme, scheme))
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled],
                                  backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            window.contentView = hosting
            defer { window.contentView = NSView() }
            hosting.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(400))
            hosting.layoutSubtreeIfNeeded()
            let picture = try #require(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
            hosting.cacheDisplay(in: hosting.bounds, to: picture)
            let data = try #require(picture.representation(using: .png, properties: [:]))
            try data.write(to: folder.appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light").png"))
        }
    }

    /// A library of its own, whose downloads only show what they are told.
    private func library() throws -> (Library, URL) {
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("first-\(UUID().uuidString)")
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let library = Library()
        library.stillLife = true
        library.downloads.stillLife = true
        return (library, scratch)
    }

    @Test func installersUnderWay() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        library.downloads.pose(Installer.all[0], .fetching(
            DownloadProgress(done: 260_000_000, total: 742_000_000, secondsLeft: 70)))
        library.downloads.pose(Installer.all[1], .fetching(DownloadProgress(done: 1_200_000_000, total: nil)))
        library.downloads.pose(Installer.all[2], .checking)
        try await draw("installers", width: 640, height: 560, InstallersView().environment(library))
    }
}
