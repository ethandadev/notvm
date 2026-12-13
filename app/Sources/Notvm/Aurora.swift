import SwiftUI

/// Soft colour drifting behind the welcome's headlines, as on the website. The first blob leans toward the pointer.
struct Aurora: View, Animatable {
    /// Whether it moves. When it does not, it holds the last frame it drew.
    var drifting: Bool
    /// How strongly it is coloured, from 0 to 1. It eases from one strength to another.
    var strength: Double

    var animatableData: Double {
        get { strength }
        set { strength = newValue }
    }

    @Environment(Pointer.self) private var pointer
    @Environment(\.welcomeLive) private var live
    @Environment(\.stillFrame) private var stillFrame
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.colorScheme) private var scheme
    /// Kept by reference, not as state: it changes every frame, and nothing else has to know.
    @State private var clock = Drift()

    static let colours: [Color] = [
        Color(red: 154 / 255, green: 91 / 255, blue: 1),
        Color(red: 1, green: 122 / 255, blue: 89 / 255),
        Color(red: 47 / 255, green: 155 / 255, blue: 1),
        Color(red: 1, green: 95 / 255, blue: 162 / 255),
    ]

    var body: some View {
        let still = reduceMotion || stillFrame
        let paused = !drifting || !live || still || pointer.idle
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: paused)) { context in
            Canvas { canvas, size in
                let t = still ? 4 : clock.advance(to: context.date, toward: unit(pointer.latest, in: size))
                draw(in: &canvas, size: size, at: t, lean: still ? nil : clock.lean)
            }
        }
        .mask {
            LinearGradient(stops: [.init(color: .black, location: 0), .init(color: .clear, location: 0.85)],
                           startPoint: .top, endPoint: .bottom)
            // `fade(atHeight:)` is this mask, for the tests.
        }
        .accessibilityHidden(true)
        .allowsHitTesting(false)
    }

    private func unit(_ point: CGPoint?, in size: CGSize) -> CGPoint? {
        guard let point, size.width > 0, size.height > 0 else { return nil }
        return CGPoint(x: point.x / size.width, y: point.y / size.height)
    }

    private func draw(in canvas: inout GraphicsContext, size: CGSize, at t: Double, lean: CGPoint?) {
        let dark = scheme == .dark
        let alpha = Self.alpha(dark: dark, strength: strength, increasedContrast: contrast == .increased,
                               reduceTransparency: reduceTransparency)
        if dark && !reduceTransparency { canvas.blendMode = .plusLighter }
        let across = Self.across(size)
        for (centre, colour) in zip(Self.centres(at: t, lean: lean), Self.colours) {
            let centre = CGPoint(x: centre.x * size.width, y: centre.y * size.height)
            let rect = CGRect(x: centre.x - across / 2, y: centre.y - across / 2, width: across, height: across)
            let gradient = Gradient(stops: Self.falloff.map { .init(color: colour.opacity(alpha * $0.share), location: $0.at) })
            canvas.fill(Path(ellipseIn: rect),
                        with: .radialGradient(gradient, center: centre, startRadius: 0, endRadius: across / 2))
        }
    }

    // MARK: Where the colour is, for the drawing and for the tests that keep the words over it readable

    /// How strongly each blob is coloured at its middle. Strong enough to colour the welcome, and faint enough that
    /// the muted words over it, wherever its blobs drift or lean, keep 5:1.
    static func alpha(dark: Bool, strength: Double, increasedContrast: Bool, reduceTransparency: Bool) -> Double {
        var alpha = (dark ? 0.18 : 0.32) * strength
        if increasedContrast { alpha *= 0.25 }
        if reduceTransparency { alpha *= 0.35 }
        return alpha
    }

    /// How a blob's colour falls away from its middle, as a share of `alpha`, by the fraction of its radius.
    static let falloff: [(at: Double, share: Double)] = [(0, 1), (0.45, 0.45), (1, 0)]

    /// How wide each blob is.
    static func across(_ size: CGSize) -> Double { 0.76 * max(size.width, size.height) }

    /// How much of the aurora is left at a height, by the fraction of the way down: it fades out toward the bottom.
    static func fade(atHeight y: Double) -> Double { max(0, 1 - y / 0.85) }

    /// The middle of each blob at a time, in the unit square, with the first drawn toward `lean`.
    static func centres(at t: Double, lean: CGPoint?) -> [CGPoint] {
        colours.indices.map { i in
            let n = Double(i)
            var x = 0.5 + 0.42 * sin(t * (0.11 + 0.03 * n) + 2 * n)
            var y = 0.32 + 0.24 * cos(t * (0.13 + 0.02 * n) + n)
            if i == 0, let lean {
                x += (lean.x - x) * 0.45
                y += (lean.y - y) * 0.45
            }
            return CGPoint(x: x, y: y)
        }
    }

    /// The aurora's own time, which runs only while it is drawn, so that it picks up where it paused rather than
    /// jumping ahead by however long it rested.
    final class Drift {
        private(set) var time = 4.0
        private var last: Date?
        /// Where the first blob is being drawn toward, in the unit square.
        private(set) var lean: CGPoint?

        func advance(to date: Date, toward target: CGPoint?) -> Double {
            // A long gap is a pause, which counts as one frame.
            let dt = min(max(date.timeIntervalSince(last ?? date), 0), 1.0 / 15)
            last = date
            time += dt
            let k = 1 - exp(-dt * 2.5)
            if let target {
                let from = lean ?? target
                lean = CGPoint(x: from.x + (target.x - from.x) * k, y: from.y + (target.y - from.y) * k)
            } else if let from = lean {
                // With the pointer gone, it eases back to drifting with the others.
                let pull = CGPoint(x: from.x + (0.5 - from.x) * k, y: from.y + (0.32 - from.y) * k)
                lean = hypot(pull.x - 0.5, pull.y - 0.32) < 0.01 ? nil : pull
            }
            return time
        }
    }
}

/// What the welcome sits on: paper in light mode, near black in dark, with the aurora over it.
struct OnboardingBackdrop: View {
    var drifting: Bool
    var strength: Double
    /// How much of the aurora shows, as it fades in on arrival and out as the welcome closes.
    var shown = 1.0

    static let paper = Color(red: 0xF5 / 255, green: 0xF5 / 255, blue: 0xF7 / 255)
    static let night = Color(red: 0x0F / 255, green: 0x0F / 255, blue: 0x12 / 255)

    /// The base colour alone, for the sheet's own background, which reaches its rounded edges.
    struct Base: View {
        @Environment(\.colorScheme) private var scheme
        var body: some View { scheme == .dark ? OnboardingBackdrop.night : OnboardingBackdrop.paper }
    }

    var body: some View {
        ZStack {
            Base()
            Aurora(drifting: drifting, strength: strength).opacity(shown)
        }
        .ignoresSafeArea()
    }
}
