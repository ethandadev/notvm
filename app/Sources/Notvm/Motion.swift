import SwiftUI

/// How things move in the app. One spring everywhere, so that the whole of it feels like one object, and nothing at
/// all where the Mac is asked to reduce motion.
extension Animation {
    /// What follows a click: quick off the mark, settling softly.
    static let flow = Animation.spring(duration: 0.45, bounce: 0.16)
    /// What follows the pointer, which has to keep up with it.
    static let follow = Animation.spring(duration: 0.3, bounce: 0.1)
}

/// Turns a picture a little toward the pointer, as if it were held in the hand, with a sheen where the light falls.
private struct Tilt: ViewModifier {
    var degrees: Double
    var lift: Double
    var corner: CGFloat
    /// Whether what tilts is opaque, and so has a shadow of its own shape.
    var casts: Bool
    @State private var at: CGPoint?
    @State private var size = CGSize(width: 1, height: 1)
    @Environment(\.accessibilityReduceMotion) private var still

    func body(content: Content) -> some View {
        // From -0.5 at the left and top edges to 0.5 at the others.
        let x = still ? 0 : at.map { Double($0.x / size.width) - 0.5 } ?? 0
        let y = still ? 0 : at.map { Double($0.y / size.height) - 0.5 } ?? 0
        content
            .overlay {
                RadialGradient(colors: [.white.opacity(0.16), .clear], center: UnitPoint(x: x + 0.5, y: y + 0.5),
                               startRadius: 0, endRadius: max(size.width, size.height) * 0.7)
                    .clipShape(.rect(cornerRadius: corner))
                    .opacity(at == nil || still ? 0 : 1)
                    .allowsHitTesting(false)
            }
            .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
            .rotation3DEffect(.degrees(y * -degrees), axis: (x: 1, y: 0, z: 0), perspective: 0.5)
            .rotation3DEffect(.degrees(x * degrees), axis: (x: 0, y: 1, z: 0), perspective: 0.5)
            .scaleEffect(at == nil || still ? 1 : lift)
            // Cast by a plain shape behind: a shadow of the picture itself would be worked out again with each one.
            .background {
                RoundedRectangle(cornerRadius: corner)
                    .fill(.black.opacity(0.9))
                    .padding(2)
                    .shadow(color: .black.opacity(at == nil ? 0.26 : 0.4), radius: at == nil ? 12 : 22,
                            x: -x * 14, y: at == nil ? 7 : 14 - y * 12)
                    .opacity(casts ? 1 : 0)
            }
            .onContinuousHover { phase in
                withAnimation(.follow) {
                    switch phase {
                    case .active(let point): at = point
                    case .ended: at = nil
                    }
                }
            }
    }
}

/// Gives way under the pointer's click, and springs back.
struct PressStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var still

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !still ? 0.965 : 1)
            .animation(.follow, value: configuration.isPressed)
    }
}

/// Arrives from just below, each a moment after the one before.
private struct Arrive: ViewModifier {
    let order: Int
    @State private var here = false
    @Environment(\.accessibilityReduceMotion) private var still

    func body(content: Content) -> some View {
        content
            .opacity(here || still ? 1 : 0)
            .offset(y: here || still ? 0 : 18)
            .scaleEffect(here || still ? 1 : 0.97)
            .onAppear {
                withAnimation(.flow.delay(min(Double(order), 8) * 0.05)) { here = true }
            }
    }
}

extension View {
    func tilts(by degrees: Double = 9, lift: Double = 1.025, corner: CGFloat = 10, casts: Bool = true) -> some View {
        modifier(Tilt(degrees: degrees, lift: lift, corner: corner, casts: casts))
    }

    func arrives(_ order: Int = 0) -> some View { modifier(Arrive(order: order)) }
}

extension AnyTransition {
    /// One page or section giving way to another.
    static var rise: AnyTransition {
        .asymmetric(insertion: .opacity.combined(with: .offset(y: 14)), removal: .opacity)
    }
}

/// A row of choices with a pane of glass that slides to the one picked.
struct SlidingPicker<Value: Hashable & Identifiable>: View {
    let values: [Value]
    @Binding var selection: Value
    let title: (Value) -> LocalizedStringKey
    @Namespace private var space
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        HStack(spacing: 2) {
            ForEach(values) { value in
                let picked = value == selection
                Button {
                    withAnimation(still ? nil : .flow) { selection = value }
                } label: {
                    Text(title(value))
                        .font(.callout.weight(.medium))
                        .lineLimit(1)
                        .foregroundStyle(picked ? .primary : .secondary)
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity)
                        .contentShape(.capsule)
                        .background {
                            if picked {
                                Capsule()
                                    .fill(.background)
                                    .shadow(color: .black.opacity(0.16), radius: 3, y: 1)
                                    .matchedGeometryEffect(id: "pane", in: space)
                            }
                        }
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(picked ? .isSelected : [])
            }
        }
        .padding(3)
        .background(.quaternary.opacity(0.6), in: .capsule)
    }
}
