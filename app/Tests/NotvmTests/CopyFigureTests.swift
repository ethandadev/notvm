import AppKit
import SwiftUI
import Testing

@testable import Notvm

@MainActor
private func graph(_ value: String?, _ pasteboard: NSPasteboard, copied: Bool = false) -> UsageGraph {
    UsageGraph(title: "Processor", value: value, points: [0.2, 0.6, 0.4], colour: .blue, pasteboard: pasteboard,
               copied: copied)
}

@MainActor
@Test func aClickOnAFigureCopiesItAsShown() async throws {
    let pasteboard = NSPasteboard.withUniqueName()
    defer { pasteboard.releaseGlobally() }
    let window = FrontWindow(graph("23%", pasteboard), width: 160, height: 60)
    defer { window.dismiss() }
    try await window.press("Processor, 23%") { pasteboard.string(forType: .string) != nil }
    #expect(pasteboard.string(forType: .string) == "23%")
    #expect(window.element("Processor, 23%")?.help == "Copies the figure")
}

@MainActor
@Test func nothingIsCopiedBeforeThereIsAFigure() async throws {
    let pasteboard = NSPasteboard.withUniqueName()
    defer { pasteboard.releaseGlobally() }
    pasteboard.clearContents()
    pasteboard.setString("kept", forType: .string)
    let window = FrontWindow(graph(nil, pasteboard), width: 160, height: 60)
    defer { window.dismiss() }
    try await until("the button to be there") { (window.element("Processor")?.frame.width ?? 0) > 0 }
    let button = try #require(window.element("Processor"))
    #expect(!button.enabled)
    let frame = window.convertFromScreen(button.frame)
    try await window.click(at: NSPoint(x: frame.midX, y: frame.midY))
    #expect(pasteboard.string(forType: .string) == "kept")
}

/// The header is of a fixed height, and what is beside and below a figure must not move when it is clicked.
@MainActor
@Test func theFigureTheCheckmarkAndNoFigureTakeTheSameRoom() {
    let pasteboard = NSPasteboard.withUniqueName()
    defer { pasteboard.releaseGlobally() }
    func size(_ view: UsageGraph) -> CGSize { NSHostingView(rootView: view).fittingSize }
    let shown = size(graph("23%", pasteboard))
    #expect(shown.width > 0 && shown.height > 0)
    #expect(size(graph("23%", pasteboard, copied: true)) == shown)
    #expect(size(graph(nil, pasteboard)) == shown)
}
