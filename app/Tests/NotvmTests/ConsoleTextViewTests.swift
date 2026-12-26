import AppKit
import Testing

@testable import Notvm

@Test func aLogThatGrowsOrLosesItsStartIsChangedOnlyAtItsEnds() {
    let lines = (1...200).map { "line \($0)\n" }
    let old = lines[0..<100].joined()
    let grown = ConsoleScrollView.change(from: old, to: old + "more\n")
    #expect(grown.dropped == 0 && grown.added == "more\n")
    let moved = ConsoleScrollView.change(from: old, to: lines[10..<120].joined())
    #expect(moved.dropped == (lines[0..<10].joined() as NSString).length && moved.added == lines[100..<120].joined())
    let other = ConsoleScrollView.change(from: old, to: "a new run\n")
    #expect(other.dropped == (old as NSString).length && other.added == "a new run\n")
    #expect(ConsoleScrollView.change(from: "", to: "x").added == "x")
}

@MainActor @Test func theConsoleViewKeepsToTheEndUntilOneScrollsUp() {
    let view = ConsoleScrollView()
    view.frame = NSRect(x: 0, y: 0, width: 400, height: 200)
    view.tile()
    let text = (1...500).map { "line \($0)\n" }.joined()
    view.show(text, follows: true)
    let end = { view.contentView.bounds.maxY >= view.textView.frame.height - 4 }
    #expect(view.textView.string == text && end())
    view.show(text + "more\n", follows: true)
    #expect(end())
    view.contentView.scroll(to: .zero)
    view.reflectScrolledClipView(view.contentView)
    view.show(text + "more\nyet more\n", follows: true)
    #expect(!end() && view.textView.string.hasSuffix("yet more\n"))
}
