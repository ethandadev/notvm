import simd
import SwiftUI

/// How the welcome's laptop stands: how far its lid is open, how it is turned, and where it is on the stage.
struct LaptopPose: Equatable, Animatable {
    /// The lid's angle from the keyboard, in degrees: 0 is shut, 90 upright, 108 open as it is used.
    var opening = 108.0
    /// Toward the viewer at the top, in degrees: below zero, the keyboard is seen from above.
    var pitch = -10.0
    /// Turned to the right, in degrees.
    var yaw = 0.0
    /// The width of the laptop, in points.
    var width = 300.0
    /// Where the middle of the upright lid is, in the welcome's points.
    var x = 360.0
    var y = 360.0
    /// Raised by this many points, or lowered when below zero.
    var lift = 0.0
    /// Grown by this much as a whole, after it is drawn in perspective.
    var scale = 1.0

    typealias Four = AnimatablePair<AnimatablePair<Double, Double>, AnimatablePair<Double, Double>>

    var animatableData: AnimatablePair<Four, Four> {
        get {
            AnimatablePair(
                AnimatablePair(AnimatablePair(opening, pitch), AnimatablePair(yaw, width)),
                AnimatablePair(AnimatablePair(x, y), AnimatablePair(lift, scale)))
        }
        set {
            (opening, pitch) = (newValue.first.first.first, newValue.first.first.second)
            (yaw, width) = (newValue.first.second.first, newValue.first.second.second)
            (x, y) = (newValue.second.first.first, newValue.second.first.second)
            (lift, scale) = (newValue.second.second.first, newValue.second.second.second)
        }
    }

    /// The laptop's proportions, from the website's.
    var lidHeight: Double { width * 0.645 }
    var depth: Double { width * 0.64 }
    var thickness: Double { width * 0.017 }
    /// The picture inside the bezel.
    var screenInset: EdgeInsets {
        EdgeInsets(top: lidHeight * 0.019, leading: width * 0.014, bottom: lidHeight * 0.026, trailing: width * 0.014)
    }
    var screenSize: CGSize {
        CGSize(width: width * (1 - 0.028), height: lidHeight * (1 - 0.019 - 0.026))
    }

    /// Where the screen is on the stage, as it is when the lid stands square on to the viewer, as at the end of the
    /// zoom. Turned or tilted, the laptop is well inside the stage, and this is near enough to say so.
    var screenFrame: CGRect {
        let size = screenSize, inset = screenInset
        let lid = CGRect(x: x - width / 2, y: y - lift - lidHeight / 2, width: width, height: lidHeight)
        let flat = CGRect(x: lid.minX + inset.leading, y: lid.minY + inset.top, width: size.width, height: size.height)
        // Grown about the middle of the lid, as the camera grows the whole laptop.
        let (cx, cy) = (x, y - lift)
        return CGRect(x: cx + (flat.minX - cx) * scale, y: cy + (flat.minY - cy) * scale,
                      width: flat.width * scale, height: flat.height * scale)
    }

    /// The part of the screen that a stage of `size` shows, in the screen's own points, once the screen has grown past
    /// the stage's edges; nil while all of it shows.
    func visibleScreen(on stage: CGSize) -> CGRect? {
        let frame = screenFrame, bounds = CGRect(origin: .zero, size: stage)
        guard !bounds.contains(frame) else { return nil }
        let shown = frame.intersection(bounds)
        guard !shown.isNull, frame.width > 0, frame.height > 0 else { return nil }
        let unit = screenSize.width / frame.width
        return CGRect(x: (shown.minX - frame.minX) * unit, y: (shown.minY - frame.minY) * unit,
                      width: shown.width * unit, height: shown.height * unit)
    }
}

/// The pointer's pull on the laptop, in degrees.
struct Lean: Equatable, Animatable {
    var yaw = 0.0
    var pitch = 0.0
    var animatableData: AnimatablePair<Double, Double> {
        get { AnimatablePair(yaw, pitch) }
        set { (yaw, pitch) = (newValue.first, newValue.second) }
    }
}

/// The welcome's laptop: one object on the stage that is never rebuilt, only posed. It is drawn from flat faces placed
/// in perspective, as on the website, and leans toward the pointer.
struct Laptop: View {
    var pose: LaptopPose
    var screen: GuestScreen
    var entry: ScreenEntry = .power
    /// How much of the pointer's lean it takes, from 0 to 1.
    var lean = 1.0
    /// Whether the light on its front edge shows that it is asleep.
    var sleeping = false
    /// What VoiceOver says it is.
    var label: String
    /// The stage it stands on, whose edges its screen keeps its bars and dock inside.
    var stage = CGSize(width: 720, height: 540)
    /// How far the screen is shown bare, without the notch and the glare, from 0 to 1: as it becomes the welcome.
    var bare = 0.0

    @Environment(Pointer.self) private var pointer
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame

    var body: some View {
        let amount = reduceMotion || stillFrame ? 0 : lean
        let toward = pointer.lean
        let leaning = Lean(yaw: toward.x * 14 * amount, pitch: -toward.y * 8 * amount)
        // The glare answers the pointer directly, so it stays even when nothing else moves.
        let glare = pointer.location.map {
            UnitPoint(x: $0.x / max(pointer.size.width, 1), y: $0.y / max(pointer.size.height, 1))
        }
        LeaningLaptop(lean: leaning, pose: pose, screen: screen, entry: entry, sleeping: sleeping, glare: glare,
                      stage: stage, bare: bare)
            .animation(reduceMotion ? nil : .follow, value: leaning)
            .allowsHitTesting(false)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityAddTraits(.isImage)
    }
}

/// Carries the lean on a spring of its own, apart from the pose, so that moving the pointer never hurries a pose
/// that is still on its way.
private struct LeaningLaptop: View, Animatable {
    var lean: Lean
    var pose: LaptopPose
    var screen: GuestScreen
    var entry: ScreenEntry
    var sleeping: Bool
    var glare: UnitPoint?
    var stage: CGSize
    var bare: Double

    var animatableData: Lean.AnimatableData {
        get { lean.animatableData }
        set { lean.animatableData = newValue }
    }

    var body: some View {
        PosedLaptop(pose: pose, lean: lean, screen: screen, entry: entry, sleeping: sleeping, glare: glare, stage: stage,
                    bare: bare)
    }
}

/// The faces, each placed by the shared camera. Drawn again on every frame of a pose's animation.
private struct PosedLaptop: View, Animatable {
    var pose: LaptopPose
    var lean: Lean
    var screen: GuestScreen
    var entry: ScreenEntry
    var sleeping: Bool
    var glare: UnitPoint?
    var stage: CGSize
    var bare: Double

    var animatableData: LaptopPose.AnimatableData {
        get { pose.animatableData }
        set { pose.animatableData = newValue }
    }

    var body: some View {
        let w = pose.width, h = pose.lidHeight, d = pose.depth, t = pose.thickness
        let camera = Camera(pose: pose, lean: lean)
        let angle = pose.opening * .pi / 180
        // Along the lid from the hinge to its top edge, and out of the screen.
        let along = SIMD3(0, -sin(angle), cos(angle))
        let out = SIMD3(0, cos(angle), sin(angle))
        let hinge = SIMD3(0, h / 2, 0)
        let top = hinge + h * along
        let x = SIMD3(1.0, 0, 0)
        let lidThickness = t * 0.6
        let showsScreen = camera.sees(out, at: hinge + h / 2 * along)
        // The picture goes dark as the lid closes past 90 degrees, and is black by 40.
        let light = min(max((pose.opening - 40) / 50, 0), 1)

        ZStack(alignment: .topLeading) {
            Ellipse()
                .fill(EllipticalGradient(stops: [
                    .init(color: .black.opacity(0.3), location: 0), .init(color: .black.opacity(0.16), location: 0.62),
                    .init(color: .clear, location: 1),
                ], center: .center, startRadiusFraction: 0, endRadiusFraction: 0.5))
                .frame(width: w * 1.14, height: d * 1.16)
                .projectionEffect(camera.face(origin: SIMD3(-w * 0.57, h / 2 + 2.4 * t, -0.08 * d), u: x, v: SIMD3(0, 0, 1)))
            KeyboardDeck(width: w)
                .equatable()
                .projectionEffect(camera.face(origin: SIMD3(-w / 2, h / 2, 0), u: x, v: SIMD3(0, 0, 1)))
            FrontEdge(width: w, sleeping: sleeping)
                .frame(width: w, height: t)
                .projectionEffect(camera.face(origin: SIMD3(-w / 2, h / 2, d), u: x, v: SIMD3(0, 1, 0)))
            Rectangle()
                .fill(Color(hex: 0xB7B9C2))
                .frame(width: w * 0.96, height: lidThickness)
                .opacity(camera.sees(along, at: top) ? 1 : 0)
                .projectionEffect(camera.face(origin: top - (w * 0.48) * x - lidThickness * out, u: x, v: out))
            LidBack(width: w)
                .opacity(showsScreen ? 0 : 1)
                .projectionEffect(camera.face(origin: top + (w / 2) * x - lidThickness * out, u: -x, v: -along))
            LidFront(pose: pose, screen: screen, entry: entry, light: light, glare: glare,
                     visible: pose.visibleScreen(on: stage), bare: bare)
                .opacity(showsScreen ? 1 : 0)
                .projectionEffect(camera.lidFace(pose))
        }
        // Every face is placed from the welcome's top leading corner, so a face larger than the welcome, as when the
        // laptop grows past its edges, must not be centred in it. A frame of no size keeps that corner where it is.
        .frame(width: 0, height: 0, alignment: .topLeading)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

/// The one point of view every face shares: turned by pitch and yaw, then seen in perspective from 2.6 widths away.
private struct Camera {
    let rotation: simd_double3x3
    let distance: Double
    let centre: CGPoint
    let scale: Double

    init(pose: LaptopPose, lean: Lean) {
        // The lean never takes the laptop past what reads well; a pose of its own may start further round.
        let yaw = min(max(pose.yaw + lean.yaw, min(-18, pose.yaw)), max(18, pose.yaw))
        let pitch = min(max(pose.pitch + lean.pitch, min(-30, pose.pitch)), max(0, pose.pitch))
        let (p, y) = (pitch * .pi / 180, yaw * .pi / 180)
        let aboutX = simd_double3x3(rows: [SIMD3(1, 0, 0), SIMD3(0, cos(p), -sin(p)), SIMD3(0, sin(p), cos(p))])
        let aboutY = simd_double3x3(rows: [SIMD3(cos(y), 0, sin(y)), SIMD3(0, 1, 0), SIMD3(-sin(y), 0, cos(y))])
        rotation = aboutX * aboutY
        distance = 2.6 * max(pose.width, 1)
        centre = CGPoint(x: pose.x, y: pose.y - pose.lift)
        scale = pose.scale
    }

    /// The lid's inner face, from its top leading corner.
    func lidFace(_ pose: LaptopPose) -> ProjectionTransform {
        let angle = pose.opening * .pi / 180
        let along = SIMD3(0, -sin(angle), cos(angle))
        let top = SIMD3(0, pose.lidHeight / 2, 0) + pose.lidHeight * along
        let x = SIMD3(1.0, 0, 0)
        return face(origin: top - (pose.width / 2) * x, u: x, v: -along)
    }

    /// Whether a face turned toward `normal`, through `point`, faces the viewer.
    func sees(_ normal: SIMD3<Double>, at point: SIMD3<Double>) -> Bool {
        let n = rotation * normal, p = rotation * point
        return simd_dot(n, SIMD3(0, 0, distance) - p) > 0
    }

    /// The transform that takes a flat face's own points, (u, v) from its top leading corner, to the welcome's: the
    /// face's corner is at `origin`, and its edges run along `u` and `v`, all in the laptop's own space, in points.
    func face(origin: SIMD3<Double>, u: SIMD3<Double>, v: SIMD3<Double>) -> ProjectionTransform {
        let o = rotation * origin, a = rotation * u, b = rotation * v
        let (d, s, cx, cy) = (distance, scale, Double(centre.x), Double(centre.y))
        // Seen from (0, 0, d): a point lands at centre + s·d·p / (d − p.z), which is a projective map of (u, v, 1).
        var m = ProjectionTransform()
        m.m11 = CGFloat((s * d * a.x - cx * a.z) / d)
        m.m21 = CGFloat((s * d * b.x - cx * b.z) / d)
        m.m31 = CGFloat((s * d * o.x + cx * (d - o.z)) / d)
        m.m12 = CGFloat((s * d * a.y - cy * a.z) / d)
        m.m22 = CGFloat((s * d * b.y - cy * b.z) / d)
        m.m32 = CGFloat((s * d * o.y + cy * (d - o.z)) / d)
        m.m13 = CGFloat(-a.z / d)
        m.m23 = CGFloat(-b.z / d)
        m.m33 = CGFloat((d - o.z) / d)
        return m
    }
}

/// The laptop's lid alone, bare of its notch and glare, drawn and placed exactly as the laptop draws it at `pose`: what
/// takes the laptop's place at the end of the zoom, which shows the same picture to the pixel.
struct BareLid: View {
    var pose: LaptopPose
    var screen: GuestScreen
    var stage: CGSize

    var body: some View {
        LidFront(pose: pose, screen: screen, entry: .cut, light: 1, glare: nil, visible: pose.visibleScreen(on: stage),
                 bare: 1)
            .projectionEffect(Camera(pose: pose, lean: Lean()).lidFace(pose))
            .frame(width: 0, height: 0, alignment: .topLeading)
            .frame(width: stage.width, height: stage.height, alignment: .topLeading)
    }
}

/// The lid as it is used: a black bezel with a notch, the screen inside, and a glare where the pointer is.
private struct LidFront: View {
    var pose: LaptopPose
    var screen: GuestScreen
    var entry: ScreenEntry
    var light: Double
    var glare: UnitPoint?
    var visible: CGRect?
    var bare: Double

    var body: some View {
        let w = pose.width, size = pose.screenSize, inset = pose.screenInset
        ZStack(alignment: .topLeading) {
            LidShape(width: w).fill(Color(hex: 0x0B0B0E))
            LidShape(width: w).strokeBorder(Color(hex: 0x8E9098), lineWidth: 1.5)
            ZStack(alignment: .top) {
                ScreenContent(screen: screen, entry: entry, size: size, visible: visible)
                Color.black.opacity(1 - light)
                Notch(width: size.width * 0.124, height: size.height * 0.035)
                    .opacity(1 - bare)
                RadialGradient(colors: [.white.opacity(0.16), .clear], center: glare ?? .top,
                               startRadius: 0, endRadius: w * 0.7)
                    .opacity(glare == nil ? 0 : light * (1 - bare))
            }
            .frame(width: size.width, height: size.height)
            .clipShape(.rect(cornerRadius: size.width * 0.01))
            .offset(x: inset.leading, y: inset.top)
        }
        .frame(width: w, height: pose.lidHeight)
    }
}

/// The notch at the top of the screen, which runs into the bezel, with the camera in it.
private struct Notch: View {
    let width: Double
    let height: Double

    var body: some View {
        UnevenRoundedRectangle(bottomLeadingRadius: height * 0.34, bottomTrailingRadius: height * 0.34)
            .fill(Color(hex: 0x0B0B0E))
            .frame(width: width, height: height)
            .overlay {
                Circle()
                    .fill(Color(hex: 0x223552))
                    .frame(width: height * 0.3)
                    .padding(height * 0.12)
                    .background(Circle().fill(Color(hex: 0x05070B)))
            }
    }
}

/// Plain aluminium, with no mark on it.
private struct LidBack: View {
    let width: Double

    var body: some View {
        LidShape(width: width)
            .fill(LinearGradient(stops: [
                .init(color: Color(hex: 0xECEEF2), location: 0), .init(color: Color(hex: 0xA9ABB5), location: 0.55),
                .init(color: Color(hex: 0xD7D8DF), location: 1),
            ], startPoint: UnitPoint(x: 0.21, y: 0), endPoint: UnitPoint(x: 0.79, y: 1)))
            .frame(width: width, height: width * 0.645)
    }
}

/// The lid's outline: rounder at the top than at the hinge.
private struct LidShape: InsettableShape {
    let width: Double
    var inset = 0.0

    func path(in rect: CGRect) -> Path {
        UnevenRoundedRectangle(topLeadingRadius: width * 0.023, bottomLeadingRadius: width * 0.005,
                               bottomTrailingRadius: width * 0.005, topTrailingRadius: width * 0.023)
            .path(in: rect.insetBy(dx: inset, dy: inset))
    }

    func inset(by amount: CGFloat) -> LidShape {
        var shape = self
        shape.inset += amount
        return shape
    }
}

/// The edge nearest the viewer, with the dip for a thumb, and the light that breathes while the laptop sleeps.
private struct FrontEdge: View {
    let width: Double
    let sleeping: Bool

    var body: some View {
        ZStack(alignment: .top) {
            UnevenRoundedRectangle(bottomLeadingRadius: width * 0.014, bottomTrailingRadius: width * 0.014)
                .fill(LinearGradient(stops: [
                    .init(color: Color(hex: 0xF4F5F8), location: 0), .init(color: Color(hex: 0xC4C6CE), location: 0.45),
                    .init(color: Color(hex: 0x92949E), location: 1),
                ], startPoint: .top, endPoint: .bottom))
            UnevenRoundedRectangle(bottomLeadingRadius: width * 0.03, bottomTrailingRadius: width * 0.03)
                .fill(Color(hex: 0xA9ABB5))
                .frame(width: width * 0.14)
                .frame(maxHeight: .infinity, alignment: .top)
                .scaleEffect(y: 0.45, anchor: .top)
            if sleeping {
                SleepLight(width: width * 0.02)
                    .frame(maxHeight: .infinity)
            }
        }
    }
}

/// The top of the base: the keys, as on the website's six rows, and the trackpad. Drawn once, as one picture.
struct KeyboardDeck: View, Equatable {
    let width: Double

    /// The keys of each row, by how wide each is.
    private static let rows: [[Double]] = [
        [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1], [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1.6],
        [1.6, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1], [2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.1],
        [2.6, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.6], [1, 1, 1, 1.3, 5.6, 1.3, 1, 1, 1, 1],
    ]

    var body: some View {
        Canvas { context, size in
            Self.draw(in: &context, size: size)
        }
        .frame(width: width, height: width * 0.64)
        .drawingGroup()
    }

    private static func draw(in context: inout GraphicsContext, size: CGSize) {
        let (w, d) = (size.width, size.height)
        let deck = Path(roundedRect: CGRect(origin: .zero, size: size), cornerRadius: w * 0.012)
        context.fill(deck, with: .linearGradient(
            Gradient(stops: [.init(color: Color(hex: 0xBFC1CA), location: 0), .init(color: Color(hex: 0xE6E7EC), location: 0.3),
                             .init(color: Color(hex: 0xD3D5DC), location: 1)]),
            startPoint: .zero, endPoint: CGPoint(x: 0, y: d)))
        // Where the lid's hinge sits in the base.
        let hinge = CGRect(x: w * 0.13, y: 0, width: w * 0.74, height: d * 0.022)
        context.fill(Path(roundedRect: hinge, cornerRadius: hinge.height * 0.5),
                     with: .linearGradient(Gradient(colors: [Color(hex: 0x2A2A2E), Color(hex: 0x55565D)]),
                                           startPoint: CGPoint(x: 0, y: hinge.minY), endPoint: CGPoint(x: 0, y: hinge.maxY)))
        let well = CGRect(x: w * 0.07, y: d * 0.06, width: w * 0.86, height: d * 0.52)
        context.fill(Path(roundedRect: well, cornerRadius: w * 0.012), with: .color(Color(hex: 0x1A1A1D)))
        let inner = well.insetBy(dx: w * 0.008, dy: w * 0.008)
        let rowGap = inner.height * 0.024
        let rowHeight = (inner.height - rowGap * Double(rows.count - 1)) / Double(rows.count)
        let keyGap = inner.width * 0.007
        let keyShade = Gradient(colors: [Color(hex: 0x35353B), Color(hex: 0x232327)])
        for (r, row) in rows.enumerated() {
            let y = inner.minY + Double(r) * (rowHeight + rowGap)
            let unit = (inner.width - keyGap * Double(row.count - 1)) / row.reduce(0, +)
            var x = inner.minX
            for (k, grow) in row.enumerated() {
                let key = CGRect(x: x, y: y, width: unit * grow, height: rowHeight)
                let shape = Path(roundedRect: key, cornerRadius: rowHeight * 0.18)
                context.fill(shape, with: .linearGradient(keyShade, startPoint: CGPoint(x: 0, y: key.minY),
                                                           endPoint: CGPoint(x: 0, y: key.maxY)))
                // The last key of the top row is the one that reads a fingerprint: a ring in it.
                if r == 0 && k == row.count - 1 {
                    let ring = key.insetBy(dx: key.width * 0.2, dy: key.height * 0.2)
                    context.stroke(Path(ellipseIn: ring), with: .color(Color(hex: 0x6A6B73)), lineWidth: key.height * 0.1)
                } else {
                    context.stroke(Path(CGRect(x: key.minX + key.width * 0.15, y: key.minY, width: key.width * 0.7, height: 0)),
                                   with: .color(.white.opacity(0.12)), lineWidth: 0.6)
                }
                x += unit * grow + keyGap
            }
        }
        let pad = CGRect(x: w * 0.3, y: d * 0.62, width: w * 0.4, height: d * 0.33)
        let padShape = Path(roundedRect: pad, cornerRadius: w * 0.012)
        context.fill(padShape, with: .color(.white.opacity(0.18)))
        context.stroke(padShape, with: .color(.black.opacity(0.16)), lineWidth: 0.8)
    }
}
