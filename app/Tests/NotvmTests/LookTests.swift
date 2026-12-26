import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// The main window's content with a machine's page up, in a window that is never ordered in.
@MainActor
private func mainWindow(_ library: Library, width: CGFloat, height: CGFloat) -> NSWindow {
    let view = ContentView()
        .environment(library)
        .environment(WiFi())
        .environment(Bluetooth())
        .environment(Connections())
        .frame(minWidth: 780, minHeight: 600)
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled],
                          backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: view)
    window.contentView?.layoutSubtreeIfNeeded()
    return window
}

@MainActor
private func machine(_ keep: Keep, _ name: String = "Debian") throws -> Machine {
    let machine = Machine(name: name, system: .linux, disk: try keep.file("\(name).img", in: keep.disks).path)
    try keep.add(machine)
    keep.library.stillLife = true
    return machine
}

/// A banner that wraps must not make the page ask for more than the window has, which puts its top above the window.
@MainActor
@Test func aPageWithABannerFitsItsWindow() async throws {
    let keep = try Keep("tall-banner")
    let machine = try machine(keep)
    keep.library.scheduledFailures[machine.id] = "The disk could not be read because another program has it open."
    keep.library.page = .machine(machine.id)
    let window = mainWindow(keep.library, width: 940, height: 660)
    defer { window.contentView = NSView() }
    try await Task.sleep(for: .milliseconds(500))
    let host = try #require(window.contentView)
    #expect(host.fittingSize.height < 700)
}
