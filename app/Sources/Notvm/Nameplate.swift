import SwiftUI

/// The names a laptop reports about itself, as a machine passing for it shows them, and the word its screen shows as
/// it starts. Only names notvm really reports.
struct Nameplate: Equatable {
    var maker: String
    var model: String
    var board: String
    var bios: String
    /// The maker's name on the screen as the machine starts: plain words, never a logo.
    var splash: String

    /// The drive every machine reports, whichever laptop it passes for.
    static let drive = "Samsung SSD 970 EVO Plus 500GB"

    /// notvm's own names, from `crates/notvm-core/src/smbios.rs`, which every machine has unless told otherwise.
    static let thinkPad = Nameplate(
        maker: "LENOVO", model: "ThinkPad X1 Carbon Gen 11", board: "21HMCTO1WW", bios: "N3XET52W (1.27)", splash: "LENOVO")

    init(maker: String, model: String, board: String, bios: String, splash: String) {
        (self.maker, self.model, self.board, self.bios, self.splash) = (maker, model, board, bios, splash)
    }

    /// The names a `Model` gives a machine. Some product names are as long as a sentence, so a shorter one is shown.
    init(model: Model) {
        func value(_ key: String) -> String { model.profile.first { $0.0 == key }?.1 ?? "" }
        maker = value("manufacturer")
        self.model = Self.shownNames[model.id] ?? value("product_name")
        board = value("board_product")
        bios = value("bios_version")
        splash = Self.splashes[model.id] ?? maker.uppercased()
    }

    private static let shownNames = [
        "Dell XPS 15": "XPS 15 9530", "HP EliteBook 840": "EliteBook 840 14 inch G10",
        "ASUS Zenbook 14": "Zenbook UX3405MA", "Framework Laptop 13": "Laptop 13 (AMD Ryzen 7040)",
    ]
    private static let splashes = [
        "Dell XPS 15": "DELL", "HP EliteBook 840": "HP", "ASUS Zenbook 14": "ASUS", "Framework Laptop 13": "FRAMEWORK",
    ]

    /// For a chip's id: empty for the ThinkPad, otherwise one of `Model.all`.
    static func forChip(_ id: String) -> Nameplate {
        Model.all.first { $0.id == id }.map(Nameplate.init(model:)) ?? thinkPad
    }
}

/// Where the lens is over the card, and how it is shaped.
struct Lens: Equatable {
    var centre = CGPoint.zero
    var radius = 0.0
    /// How far it is drawn out along the way it moves, up to 0.12.
    var stretch = 0.0
    /// The angle of that, in radians.
    var heading = 0.0
    /// How much the truth under it is enlarged.
    var magnification = 1.0
}

/// The names a machine shows, on glass, with a lens that shows what is really there beneath them.
struct NameplateCard: View {
    let plate: Nameplate
    let serial: String
    @Binding var revealed: Bool
    /// Whether the lens has already crossed the card by itself, once in this welcome.
    @Binding var swept: Bool
    /// For a picture of the card: a lens already resting here.
    var restingLens: CGPoint?

    @State private var lens = Lens()
    /// How much the truth shows where the lens is, which under Reduce Motion fades rather than the lens growing.
    @State private var truthShown = 1.0
    @State private var inside = false
    @State private var size = CGSize(width: 380, height: 196)
    @State private var last: CGPoint?
    @State private var relax: Task<Void, Never>?
    @State private var sweep: Task<Void, Never>?
    @FocusState private var focused: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.stillFrame) private var stillFrame
    @Environment(\.welcomeLive) private var live

    static let labels = [
        String(localized: "Maker"), String(localized: "Model"), String(localized: "Motherboard"), String(localized: "BIOS"),
        String(localized: "Drive"), String(localized: "Serial number"),
    ]
    static let truths = [
        String(localized: "Apple, actually"), String(localized: "A window on your Mac"),
        String(localized: "There isn't one"), String(localized: "Firmware that comes with notvm"),
        String(localized: "A file on your Mac"), String(localized: "Made up"),
    ]

    /// The height of a row of one line.
    static let rowHeight = 28.0

    private var values: [String] { [plate.maker, plate.model, plate.board, plate.bios, Nameplate.drive, serial] }
    private var fullRadius: Double { 1.05 * hypot(size.width, size.height) }

    var body: some View {
        let shown = shownLens
        ZStack {
            face(truth: false)
            face(truth: true)
                .opacity(truthShown)
                .scaleEffect(shown.magnification, anchor: UnitPoint(x: shown.centre.x / max(size.width, 1),
                                                                     y: shown.centre.y / max(size.height, 1)))
                .mask { lensShape(shown) }
                .compositingGroup()
                .shadow(color: .black.opacity(rimOpacity(shown) * 0.35), radius: 18, y: 10)
        }
        // Over the faces rather than among them, because the rim is placed at a point and would take all the room.
        .overlay {
            LensRim(lens: shown, reduceTransparency: reduceTransparency)
                .opacity(rimOpacity(shown))
                .allowsHitTesting(false)
        }
        .clipShape(.rect(cornerRadius: 20))
        .welcomeGlass(.rect(cornerRadius: 20))
        .overlay {
            RoundedRectangle(cornerRadius: 20).strokeBorder(Color.accentColor, lineWidth: 2).opacity(focused ? 0.8 : 0)
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
        .contentShape(.rect(cornerRadius: 20))
        .onContinuousHover { phase in hover(phase) }
        .onTapGesture { revealed.toggle() }
        .focusable()
        .focusEffectDisabled()
        .focused($focused)
        .onKeyPress(.space) {
            revealed.toggle()
            return .handled
        }
        .onChange(of: revealed) { _, open in grow(open) }
        .onAppear(perform: sweepOnce)
        .onDisappear {
            sweep?.cancel()
            relax?.cancel()
        }
        .accessibilityElement(children: .contain)
        .accessibilityAction(named: Text("Show what's underneath")) { revealed.toggle() }
    }

    /// What is drawn: the lens as it is, or, in a picture, where it was asked to rest.
    private var shownLens: Lens {
        if stillFrame {
            if revealed { return Lens(centre: CGPoint(x: size.width / 2, y: size.height / 2), radius: fullRadius) }
            if let restingLens { return Lens(centre: restingLens, radius: 52, magnification: 1.1) }
        }
        return lens
    }

    /// The rim, the highlight and the enlargement go once the lens is larger than a lens.
    private func rimOpacity(_ lens: Lens) -> Double {
        lens.radius > 104 || lens.radius < 1 ? 0 : 1
    }

    private func lensShape(_ lens: Lens) -> some View {
        let long = lens.radius * (1 + lens.stretch), short = lens.radius * (1 - lens.stretch * 0.5)
        return Ellipse()
            .frame(width: max(long * 2, 0), height: max(short * 2, 0))
            .rotationEffect(.radians(lens.heading))
            .position(lens.centre)
            .frame(width: size.width, height: size.height)
    }

    /// One face of the card. Both faces hold both sets of words, the other face's hidden, so that every row is as tall
    /// on one as on the other and each truth lies exactly under the name it answers. The labels take the width of the
    /// longest, and the names the rest, so that every name is set at the same size; one too long for its row wraps.
    private func face(truth: Bool) -> some View {
        let ink = truth ? (scheme == .dark ? Color(hex: 0x1D1D1F) : .white) : Ink.primary(scheme)
        let muted = truth ? ink.opacity(0.62) : Ink.muted(scheme)
        return Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 0) {
            ForEach(Self.labels.indices, id: \.self) { index in
                if index > 0 {
                    Rectangle().fill(muted.opacity(0.25)).frame(height: 0.5)
                }
                GridRow {
                    Text(Self.labels[index])
                        .font(.system(size: 12))
                        .foregroundStyle(muted)
                        .accessibilityHidden(true)
                    ZStack(alignment: .leading) {
                        ShuffleText(text: values[index]).opacity(truth ? 0 : 1)
                        Text(Self.truths[index]).opacity(truth ? 1 : 0)
                    }
                    .font(.system(size: 14, weight: .semibold))
                    .monospacedDigit()
                    .foregroundStyle(ink)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.vertical, 5)
                    .frame(maxWidth: .infinity, minHeight: Self.rowHeight, alignment: .leading)
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("\(Self.labels[index]), \(revealed ? Self.truths[index] : values[index])")
                }
            }
        }
        .padding(14)
        .background {
            if truth { Rectangle().fill(scheme == .dark ? Color(hex: 0xF5F5F7) : Color(hex: 0x1D1D1F)) }
        }
        .accessibilityHidden(truth)
    }

    private func hover(_ phase: HoverPhase) {
        switch phase {
        case .active(let point):
            sweep?.cancel()
            swept = true
            if !inside {
                inside = true
                lens.centre = point
                if !revealed {
                    withAnimation(reduceMotion ? nil : .spring(duration: 0.35, bounce: 0.3)) {
                        lens.radius = 52
                        lens.magnification = reduceMotion ? 1 : 1.1
                    }
                }
            }
            follow(to: point)
        case .ended:
            inside = false
            last = nil
            guard !revealed else { return }
            withAnimation(reduceMotion ? nil : .spring(duration: 0.35, bounce: 0.3)) { lens.radius = 0 }
        }
    }

    /// The lens follows, drawn out a little along the way it goes, and rounds again once it stops.
    private func follow(to point: CGPoint) {
        guard !revealed else { return }
        if reduceMotion {
            lens.centre = point
            return
        }
        let stretch: Double, heading: Double
        if let last {
            let (dx, dy) = (point.x - last.x, point.y - last.y)
            stretch = min(hypot(dx, dy) / 40, 1) * 0.12
            heading = atan2(dy, dx)
        } else {
            (stretch, heading) = (0, lens.heading)
        }
        last = point
        withAnimation(.follow) {
            lens.centre = point
            lens.stretch = stretch
            lens.heading = heading
        }
        relax?.cancel()
        relax = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(90))
            guard !Task.isCancelled else { return }
            withAnimation(.follow) { lens.stretch = 0 }
        }
    }

    /// Covers the whole card with the truth, or goes back to being a lens, or to nothing.
    private func grow(_ open: Bool) {
        sweep?.cancel()
        if reduceMotion {
            // The lens takes its new size at once, unseen, and the truth fades in or out across the whole card.
            if open {
                withTransaction(Transaction(animation: nil)) {
                    truthShown = 0
                    lens.centre = CGPoint(x: size.width / 2, y: size.height / 2)
                    lens.magnification = 1
                    lens.radius = fullRadius
                }
                withAnimation(.easeInOut(duration: 0.2)) { truthShown = 1 }
            } else {
                withAnimation(.easeInOut(duration: 0.2), completionCriteria: .logicallyComplete) {
                    truthShown = 0
                } completion: {
                    guard !revealed else { return }
                    withTransaction(Transaction(animation: nil)) {
                        lens.radius = inside ? 52 : 0
                        truthShown = 1
                    }
                }
            }
            return
        }
        withAnimation(.spring(duration: 0.6, bounce: 0.1)) {
            if open {
                lens.radius = fullRadius
                lens.magnification = 1
                lens.stretch = 0
            } else {
                lens.radius = inside ? 52 : 0
                lens.magnification = 1.1
            }
        }
    }

    /// Once in a welcome, the lens crosses the card by itself, to show that there is something to find.
    private func sweepOnce() {
        guard !swept, !reduceMotion, !stillFrame, live else { return }
        swept = true
        sweep = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(500))
            guard !Task.isCancelled, !inside, !revealed else { return }
            let w = size.width, h = size.height
            lens.centre = CGPoint(x: w * 0.2, y: h * 0.5)
            withAnimation(.spring(duration: 0.35, bounce: 0.3)) {
                lens.radius = 52
                lens.magnification = 1.1
            }
            // The keyframes of its height as it crosses: middle, low, middle, high, middle.
            let heights = [0.5, 0.68, 0.5, 0.32, 0.5]
            for step in 1..<heights.count {
                let x = 0.2 + 0.65 * Double(step) / Double(heights.count - 1)
                withAnimation(.easeInOut(duration: 0.55)) { lens.centre = CGPoint(x: w * x, y: h * heights[step]) }
                try? await Task.sleep(for: .milliseconds(550))
                guard !Task.isCancelled, !inside else { return }
            }
            withAnimation(.spring(duration: 0.35, bounce: 0.3)) { lens.radius = 0 }
        }
    }
}

/// The lens's edge, drawn rather than made of system glass: a bright rim, a coloured inner edge and a highlight.
private struct LensRim: View {
    let lens: Lens
    let reduceTransparency: Bool

    var body: some View {
        let long = lens.radius * (1 + lens.stretch), short = lens.radius * (1 - lens.stretch * 0.5)
        let blue = Color(red: 47 / 255, green: 155 / 255, blue: 1), pink = Color(red: 1, green: 95 / 255, blue: 162 / 255)
        ZStack {
            Ellipse()
                .strokeBorder(AngularGradient(colors: [pink, Color(hex: 0x9A5BFF), blue, Color(hex: 0x9A5BFF), pink],
                                              center: .center), lineWidth: 6)
                .opacity(reduceTransparency ? 1 : 0.45)
            Ellipse()
                .strokeBorder(LinearGradient(colors: [.white.opacity(0.9), .white.opacity(0.4)], startPoint: .top,
                                             endPoint: .bottom), lineWidth: 1.5)
            Ellipse()
                .fill(LinearGradient(colors: [.white.opacity(0.55), .white.opacity(0)], startPoint: .top, endPoint: .bottom))
                .frame(width: long * 2 * 0.36, height: short * 2 * 0.17)
                .rotationEffect(.degrees(-24))
                .offset(x: -long * 0.32, y: -short * 0.52)
        }
        .frame(width: max(long * 2, 0), height: max(short * 2, 0))
        .rotationEffect(.radians(lens.heading))
        .position(lens.centre)
    }
}

/// Text that, when it changes, shuffles through letters and settles from left to right, two letters at a time. What
/// the old and new text have in common at the start stays still.
struct ShuffleText: View {
    let text: String
    @State private var shown: String?
    @State private var task: Task<Void, Never>?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.welcomeLive) private var live

    private static let letters = Array("ABCDEFGHKMNPRSTXZ0123456789")

    var body: some View {
        Text(verbatim: shown ?? text)
            .accessibilityLabel(text)
            .onChange(of: text) { old, new in shuffle(from: old, to: new) }
            .onDisappear { task?.cancel() }
    }

    private func shuffle(from old: String, to new: String) {
        task?.cancel()
        guard !reduceMotion, live else {
            shown = nil
            return
        }
        let target = Array(new)
        let kept = zip(old, new).prefix { $0 == $1 }.count
        task = Task { @MainActor in
            var settled = kept
            while settled < target.count {
                shown = String(target.enumerated().map { index, character in
                    index < settled || character == " " ? character : Self.letters.randomElement() ?? character
                })
                try? await Task.sleep(for: .milliseconds(28))
                if Task.isCancelled { return }
                settled += 2
            }
            shown = nil
        }
    }
}
