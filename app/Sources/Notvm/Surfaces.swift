import SwiftUI

/// An edge for a panel that is otherwise told from the window only by a faint fill, when Increase Contrast is on.
private struct ContrastEdge<S: InsettableShape>: ViewModifier {
    let shape: S
    let color: Color
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        content.overlay {
            if contrast == .increased {
                shape.strokeBorder(color.opacity(0.6), lineWidth: 1).allowsHitTesting(false)
            }
        }
    }
}

extension View {
    /// Draws `shape`'s outline over this view under Increase Contrast, and nothing otherwise. Give a capsule as a
    /// `.circular` one: the outline of a continuous one is drawn with a tick at each end.
    func contrastEdge(_ shape: some InsettableShape, color: Color = .primary) -> some View {
        modifier(ContrastEdge(shape: shape, color: color))
    }
}
