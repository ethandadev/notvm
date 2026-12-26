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

/// The radii of panels: an outer corner is the inner one plus the space between them.
enum Corner {
    static let inner: CGFloat = 8
    static let panel: CGFloat = 12
    static let notice: CGFloat = 18
    static let card: CGFloat = 24
    static let float: CGFloat = 28
}

/// The steps between things: a symbol and its word, two buttons, what is inside a card, two groups, the page's margin,
/// and a screen and the words beside it.
enum Space {
    static let tight: CGFloat = 4
    static let small: CGFloat = 8
    static let medium: CGFloat = 12
    static let large: CGFloat = 16
    static let page: CGFloat = 20
    static let wide: CGFloat = 24
}

extension View {
    /// Capsules for every button inside; a single icon asks for a circle itself. Once at each window's root,
    /// outside its sheets and popovers, so that they are round too.
    func roundControls() -> some View { buttonBorderShape(.capsule) }
}

extension Image {
    /// The dots of a round menu, in a square as large as a round button's symbol: a menu takes no frame from its label,
    /// and without one its circle comes out smaller than a button's.
    static var roundMenuDots: Image {
        Image(size: CGSize(width: 16, height: 16)) { context in
            let dots = Text(Image(systemName: "ellipsis")).font(.system(size: 13, weight: .semibold))
            context.draw(context.resolve(dots), at: CGPoint(x: 8, y: 8))
        }
        .renderingMode(.template)
    }
}

/// Words that warn, or say what failed, in the text's own colour with only the triangle tinted: whole sentences in
/// orange or red are hard to read in light mode.
struct WarningLabel: View {
    let text: String
    /// A red triangle for what has failed; an orange one for what to watch out for.
    var failed = false
    var words = AnyShapeStyle(.primary)

    var body: some View {
        Label {
            Text(text).foregroundStyle(words).fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: "exclamationmark.triangle").foregroundStyle(failed ? Color.red : .orange)
        }
    }
}

/// The dimming behind what floats over the window, over the toolbar too, so that the whole of it steps back. A view of
/// its own, so that it only fades while the panel over it grows.
struct Scrim: View {
    let shade: Double
    let close: () -> Void

    var body: some View {
        Color.black.opacity(shade)
            .contentShape(.rect)
            .onTapGesture(perform: close)
            .accessibilityHidden(true)
            .ignoresSafeArea()
    }
}

/// Liquid Glass for what floats over the window. Opaque with a hairline under Reduce Transparency, and in a picture of
/// the app, where glass is not drawn.
private struct FloatingGlass<S: InsettableShape>: ViewModifier {
    let shape: S
    let tint: Color?
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.stillFrame) private var stillFrame

    func body(content: Content) -> some View {
        Group {
            // Not `.identity` glass for the opaque form: what is under a glass effect of any kind is not drawn in its
            // own colours in a picture.
            if reduceTransparency || stillFrame {
                content
                    .background(Color(nsColor: .windowBackgroundColor), in: shape)
                    .overlay { shape.strokeBorder(.separator).allowsHitTesting(false) }
            } else {
                // The edge a second time, inside the glass: over it, it does not show in a glass container.
                content.contrastEdge(shape).glassEffect(.regular.tint(tint), in: shape)
            }
        }
        .contrastEdge(shape)
    }
}

extension View {
    func floatingGlass(_ shape: some InsettableShape, tint: Color? = nil) -> some View {
        modifier(FloatingGlass(shape: shape, tint: tint))
    }
}

/// A bar that floats over the top of what scrolls, which fades softly as it passes under. In a picture of the app it
/// is a plain inset: offscreen the system's edge effect is drawn over the whole of what scrolls, and hides it.
private struct FloatingBar<Bar: View>: ViewModifier {
    let bar: Bar
    @Environment(\.stillFrame) private var stillFrame

    func body(content: Content) -> some View {
        if stillFrame {
            content.safeAreaInset(edge: .top, spacing: 0) { bar }
        } else {
            content
                .safeAreaBar(edge: .top, spacing: 0) { bar }
                .scrollEdgeEffectStyle(.soft, for: .top)
        }
    }
}

extension View {
    func floatingBar(@ViewBuilder _ bar: () -> some View) -> some View { modifier(FloatingBar(bar: bar())) }
}
