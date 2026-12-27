import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures, in light and dark, of the header's two graphs at rest, just after a click on a figure and before the first figure. Drawn only when
/// NOTVM_FIND_SNAPSHOTS names a folder to put them in. Drawn in the process, so glass and blur may be missing:
///
///     NOTVM_FIND_SNAPSHOTS=/tmp/find swift test --filter findingPictures
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_FIND_SNAPSHOTS"]?.isEmpty == false))
func findingPictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_FIND_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let pasteboard = NSPasteboard.withUniqueName()
    defer { pasteboard.releaseGlobally() }
    let usage = Samples.usage(cpus: 4, memoryGB: 8)

    func graphs(copied: Bool, waiting: Bool = false) -> some View {
        HStack(spacing: 24) {
            UsageGraph(title: "Processor", value: waiting ? nil : "23%", points: usage.map { $0.cores / 4 }, colour: .blue,
                       pasteboard: pasteboard, copied: copied)
            UsageGraph(title: "Memory", value: waiting ? nil : "3.2 GB",
                       points: usage.map { Double($0.memory) / Double(8 << 30) }, colour: .purple,
                       pasteboard: pasteboard)
        }
        .padding(Space.page)
        .background(Color(nsColor: .windowBackgroundColor))
    }
    // Drawn as soon as it is laid out: the checkmark goes after a moment, which a busy Mac may let pass.
    func draw(_ view: some View, _ name: String, _ appearance: NSAppearance.Name) throws {
        let host = NSHostingView(rootView: view)
        host.appearance = NSAppearance(named: appearance)
        host.frame.size = host.fittingSize
        host.layoutSubtreeIfNeeded()
        let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        try #require(picture.representation(using: .png, properties: [:])).write(to: out.appendingPathComponent(name))
    }
    for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
        NSApplication.shared.appearance = NSAppearance(named: appearance)
        try draw(graphs(copied: false), "graphs-rest-\(mode).png", appearance)
        try draw(graphs(copied: true), "graphs-copied-\(mode).png", appearance)
        // Before the first figure, when the buttons are off: nothing may look dimmed.
        try draw(graphs(copied: false, waiting: true), "graphs-waiting-\(mode).png", appearance)
    }
    NSApplication.shared.appearance = nil
}
