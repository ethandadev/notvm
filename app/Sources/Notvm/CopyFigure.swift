import AppKit
import SwiftUI

/// One of the header's graphs as a button that copies its figure. At rest it looks as the graph alone does, so that
/// whoever does not want this never notices it.
struct CopyFigure<Graph: View>: View {
    /// What the figure is of, as VoiceOver reads it before the figure.
    let title: String
    /// As shown, and none before the first one is there.
    let figure: String?
    let pasteboard: NSPasteboard
    /// Drawn with whether the figure was just copied, for its `CopiedFigure`.
    let graph: (_ copied: Bool) -> Graph
    /// Kept here, so that it lives through the figure changing every second.
    @State private var copied: Bool

    /// `copied` is how it starts out, for what measures it just after a click.
    init(_ title: String, figure: String?, pasteboard: NSPasteboard = .general, copied: Bool = false,
         @ViewBuilder graph: @escaping (_ copied: Bool) -> Graph) {
        self.title = title
        self.figure = figure
        self.pasteboard = pasteboard
        self.graph = graph
        _copied = State(initialValue: copied)
    }

    var body: some View {
        Button {
            guard let figure else { return }
            pasteboard.clearContents()
            pasteboard.setString(figure, forType: .string)
            copied = true
            // The tick is all that shows it, which is not heard.
            AccessibilityNotification.Announcement(String(localized: "Copied")).post()
        } label: {
            // The room between the title, the figure and the line is part of the target too.
            graph(copied).contentShape(.rect)
        }
        // Not the plain style, which dims what is off: before the first figure it is to look no different.
        .buttonStyle(PressStyle())
        .disabled(figure == nil)
        .help("Click to copy")
        .accessibilityLabel(figure.map { "\(title), \($0)" } ?? title)
        .accessibilityHint("Copies the figure")
        .task(id: copied) {
            guard copied else { return }
            try? await Task.sleep(for: .seconds(1.5))
            copied = false
        }
    }
}

/// A graph's figure, with a checkmark in its place once it is copied. The checkmark is laid over the figure's own room,
/// so that nothing beside or below it moves.
struct CopiedFigure: View {
    @Environment(\.accessibilityReduceMotion) private var still
    let figure: String
    let copied: Bool

    var body: some View {
        Text(figure)
            .lineLimit(1)
            .opacity(copied ? 0 : 1)
            .overlay(alignment: .trailing) {
                Image(systemName: "checkmark")
                    // With Reduce Motion it only fades.
                    .scaleEffect(copied || still ? 1 : 0.5)
                    .opacity(copied ? 1 : 0)
                    .accessibilityHidden(true)
            }
            .font(.callout.weight(.semibold).monospacedDigit())
            .animation(.moves(.follow, still: still), value: copied)
    }
}
