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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame

    func body(content: Content) -> some View {
        let still = reduceMotion || stillFrame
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
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 2) {
            ForEach(values) { value in
                let picked = value == selection
                Button {
                    withAnimation(still ? nil : .flow) { selection = value }
                } label: {
                    Text(title(value))
                        // Told by weight and an edge as well as by the pane, which is faint in light mode.
                        .font(.callout.weight(picked ? .semibold : .medium))
                        .lineLimit(1)
                        .foregroundStyle(picked ? .primary : .secondary)
                        .padding(.vertical, 6)
                        .frame(maxWidth: .infinity)
                        .contentShape(.capsule)
                        .background {
                            if picked {
                                // Lighter than the track in both appearances, as the welcome's picker is.
                                Capsule()
                                    .fill(.white.opacity(scheme == .dark ? 0.18 : 0.88))
                                    .shadow(color: .black.opacity(0.16), radius: 3, y: 1)
                                    .overlay { Capsule(style: .circular).strokeBorder(.separator, lineWidth: 0.5) }
                                    .contrastEdge(Capsule(style: .circular))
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
        .contrastEdge(Capsule(style: .circular))
    }
}

extension Animation {
    /// A whole object moving to a new place on the stage: slower than `flow`, because it is larger and further.
    static let travel = Animation.spring(duration: 0.8, bounce: 0.12)
    /// Words coming up into place: fast at first, with a long, soft landing.
    static let rise = Animation.timingCurve(0.2, 0.8, 0.2, 1, duration: 1.1)
}

extension EnvironmentValues {
    /// Set when the app is drawn as a picture rather than shown, so that everything is drawn where it ends up.
    @Entry var stillFrame = false
}

/// Fades up from a blur, a moment after the view appears.
private struct Unblur: ViewModifier {
    let delay: Double
    @State private var here = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame

    func body(content: Content) -> some View {
        let shown = here || stillFrame
        content
            .opacity(shown ? 1 : 0)
            .offset(y: shown || reduceMotion ? 0 : 18)
            .blur(radius: shown || reduceMotion ? 0 : 8)
            .onAppear {
                // With motion reduced, it only fades, and quickly.
                let curve = reduceMotion ? Animation.easeOut(duration: 0.2) : .timingCurve(0.2, 0.8, 0.2, 1, duration: 1)
                withAnimation(curve.delay(reduceMotion ? 0 : delay)) { here = true }
            }
    }
}

/// Moves a little toward the pointer when it comes close, as if drawn to it, and springs back when it leaves.
private struct Magnet: ViewModifier {
    @Environment(Pointer.self) private var pointer
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var frame = CGRect.zero

    func body(content: Content) -> some View {
        content
            .offset(pull)
            .animation(.spring(duration: 0.35, bounce: 0.35), value: pull)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Pointer.space)) } action: { frame = $0 }
    }

    private var pull: CGSize {
        guard !reduceMotion, let at = pointer.location, frame.insetBy(dx: -24, dy: -24).contains(at) else { return .zero }
        return CGSize(width: (at.x - frame.midX) * 0.18, height: (at.y - frame.midY) * 0.28)
    }
}

extension View {
    /// Arrives with the welcome's headlines: up from a blur, `delay` seconds after it appears.
    func unblurs(delay: Double = 0) -> some View { modifier(Unblur(delay: delay)) }

    /// Leans toward the pointer within 24 points of it. Reads `Pointer` from the environment.
    func magnet() -> some View { modifier(Magnet()) }
}

/// A headline whose lines rise into place from below, one after another, each from behind an edge of its own.
struct RisingHeadline: View {
    let lines: [String]
    var size: CGFloat
    var tracking: CGFloat
    /// When the first line sets off, after the headline appears.
    var delay = 0.0
    @State private var up = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame

    var body: some View {
        let risen = up || stillFrame
        // Set as tight as the website's headline, about 0.98 of the size from one line to the next, rather than the
        // font's own 1.19. Each line keeps its whole height inside its own edge, so no letter of it is cut as it
        // rises; the edges simply overlap.
        VStack(spacing: -size * 0.21) {
            ForEach(Array(lines.enumerated()), id: \.offset) { index, line in
                Text(line)
                    .font(.system(size: size, weight: .bold))
                    .tracking(tracking)
                    .lineLimit(1)
                    .minimumScaleFactor(0.7)
                    // A little room at the ends, so that the edge that hides the line does not cut its letters.
                    .padding(.horizontal, size * 0.1)
                    .offset(y: risen || reduceMotion ? 0 : size * 1.2 * 1.05)
                    .rotationEffect(.degrees(risen || reduceMotion ? 0 : 3), anchor: .bottomLeading)
                    .opacity(risen || !reduceMotion ? 1 : 0)
                    .clipped()
                    .animation(
                        reduceMotion ? .easeOut(duration: 0.2) : Animation.rise.delay(delay + 0.12 * Double(index)),
                        value: risen)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(lines.joined(separator: " "))
        .accessibilityAddTraits(.isHeader)
        .onAppear { up = true }
    }
}

/// Where the pointer is over the welcome, for the few things that follow it: the laptop, the aurora and the magnetic
/// buttons. It is kept apart from the views' own state, so that moving the pointer redraws only those.
@MainActor
@Observable
final class Pointer {
    /// The coordinate space the location is in, which is the whole of the welcome.
    nonisolated static let space = "welcome"

    /// Where it is, or nil while it is outside the welcome.
    private(set) var location: CGPoint?
    /// The size of what it moves over.
    var size = CGSize(width: 720, height: 540)
    /// Whether nothing has been touched for a while, so that what moves on its own can rest.
    private(set) var idle = false
    /// The same location, read without being watched, by what is drawn frame by frame anyway.
    @ObservationIgnored private(set) var latest: CGPoint?
    @ObservationIgnored private var lastInput = Date.now
    @ObservationIgnored private var resting: Task<Void, Never>?

    /// How long after the last input the aurora stops drifting.
    nonisolated static let restAfter = 12.0

    /// From -0.5 at the leading and top edges to 0.5 at the others, and nothing while the pointer is away.
    var lean: CGPoint {
        guard let location, size.width > 0, size.height > 0 else { return .zero }
        return CGPoint(x: min(max(location.x / size.width, 0), 1) - 0.5, y: min(max(location.y / size.height, 0), 1) - 0.5)
    }

    func move(to point: CGPoint?) {
        location = point
        latest = point
        touched()
    }

    /// Any input at all, pointer or keys, which wakes what rests.
    func touched() {
        lastInput = .now
        if idle { idle = false }
        guard resting == nil else { return }
        resting = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                let left = Self.restAfter - Date.now.timeIntervalSince(lastInput)
                if left <= 0 {
                    idle = true
                    resting = nil
                    return
                }
                try? await Task.sleep(for: .seconds(left))
            }
        }
    }

    /// Stops the watch for rest, when the welcome goes.
    func stop() {
        resting?.cancel()
        resting = nil
    }
}
