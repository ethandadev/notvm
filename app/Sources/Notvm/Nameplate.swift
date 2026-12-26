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

    /// The drive a machine reports, whichever laptop it passes for, where its disk is of no size a drive is sold in.
    static let drive = "Samsung SSD 970 EVO Plus 500GB"

    /// The drive a new machine with a disk of `gigabytes` reports.
    static func drive(forDisk gigabytes: Int) -> String {
        Machine.driveModel(for: UInt64(gigabytes) << 30) ?? drive
    }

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
        "Surface Laptop 7": "Surface Laptop, 7th Edition", "ThinkPad T14s Gen 6": "ThinkPad T14s Gen 6",
        "Dell XPS 13 9345": "XPS 13 9345",
    ]
    private static let splashes = [
        "Dell XPS 15": "DELL", "HP EliteBook 840": "HP", "ASUS Zenbook 14": "ASUS", "Framework Laptop 13": "FRAMEWORK",
        "Surface Laptop 7": "MICROSOFT", "ThinkPad T14s Gen 6": "LENOVO", "Dell XPS 13 9345": "DELL",
    ]

    /// For a chip's id: empty for the ThinkPad, otherwise one of `Model.all`.
    static func forChip(_ id: String) -> Nameplate {
        Model.all.first { $0.id == id }.map(Nameplate.init(model:)) ?? thinkPad
    }
}

/// Where the lens is over the card, and how far it has opened. It lies over one row at a time, as wide as the card,
/// so that the truth under it is always read whole; between rows only as it glides from one to the next.
struct Lens: Equatable, Animatable {
    /// The row it is over: a whole number at rest, and in between as it moves.
    var row = 0.0
    /// How far it has swelled into being, from 0 to 1.
    var open = 0.0
    /// How far it has grown to cover the whole card, from 0 to 1.
    var cover = 0.0
    /// Across the card, where it swells from and shrinks back to: where the pointer came in.
    var origin = 0.5

    var animatableData: AnimatablePair<AnimatablePair<Double, Double>, AnimatablePair<Double, Double>> {
        get { AnimatablePair(AnimatablePair(row, open), AnimatablePair(cover, origin)) }
        set { (row, open, cover, origin) = (newValue.first.first, newValue.first.second, newValue.second.first, newValue.second.second) }
    }

    /// How far past its row it reaches, above and below, and how far in from the card's sides it stops.
    static let overhang = 3.0
    static let margin = 6.0

    /// Where it is in a card of `bounds` whose rows are at `rows`, and how round its corners are.
    func frame(rows: [CGRect], in bounds: CGRect) -> (rect: CGRect, radius: Double) {
        guard open > 0.001, !rows.isEmpty else { return (CGRect(x: bounds.midX, y: bounds.midY, width: 0, height: 0), 0) }
        let clamped = min(max(row, 0), Double(rows.count - 1))
        let lower = Int(clamped.rounded(.down)), upper = min(lower + 1, rows.count - 1)
        let f = clamped - Double(lower)
        func mix(_ a: Double, _ b: Double, _ t: Double) -> Double { a + (b - a) * t }
        let top = mix(rows[lower].minY, rows[upper].minY, f) - Self.overhang
        let bottom = mix(rows[lower].maxY, rows[upper].maxY, f) + Self.overhang
        let width = bounds.width - 2 * Self.margin, height = bottom - top
        // It swells from a small capsule where the pointer came in to the width of the row.
        let grown = CGSize(width: width * (0.3 + 0.7 * open), height: height * open)
        let centre = CGPoint(x: mix(bounds.minX + origin * bounds.width, bounds.midX, open), y: (top + bottom) / 2)
        let pill = CGRect(x: centre.x - grown.width / 2, y: centre.y - grown.height / 2,
                          width: grown.width, height: grown.height)
        let rect = CGRect(x: mix(pill.minX, bounds.minX, cover), y: mix(pill.minY, bounds.minY, cover),
                          width: mix(pill.width, bounds.width, cover), height: mix(pill.height, bounds.height, cover))
        return (rect, mix(pill.height / 2, NameplateCard.cornerRadius, cover))
    }
}

/// The lens's outline, for its mask, its shadow and its rim.
private struct LensShape: Shape {
    var lens: Lens
    var rows: [CGRect]
    /// Drawn this much inside the lens's own edge.
    var inset = 0.0
    /// Only its upper half, where its highlight lies.
    var upperHalf = false

    var animatableData: Lens.AnimatableData {
        get { lens.animatableData }
        set { lens.animatableData = newValue }
    }

    func path(in rect: CGRect) -> Path {
        let (frame, radius) = lens.frame(rows: rows, in: rect)
        guard frame.width > 2 * inset, frame.height > 2 * inset else { return Path() }
        let path = Path(roundedRect: frame.insetBy(dx: inset, dy: inset), cornerRadius: max(radius - inset, 0))
        guard upperHalf else { return path }
        return path.intersection(Path(CGRect(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height / 2)))
    }
}

/// The names a machine shows, on glass, with a lens that shows what is really there beneath them.
struct NameplateCard: View {
    let plate: Nameplate
    let serial: String
    @Binding var revealed: Bool
    /// Whether the lens has already crossed the card by itself, once in this welcome.
    @Binding var swept: Bool
    /// For a picture of the card: a lens already resting over this row.
    var restingRow: Int?

    @State private var lens = Lens()
    /// How much the truth shows where the lens is, which under Reduce Motion fades rather than the lens growing.
    @State private var truthShown = 1.0
    @State private var inside = false
    /// The row the pointer is over.
    @State private var hovered = 0
    @State private var size = CGSize(width: 396, height: 196)
    /// Where each row is, as the names lay it out.
    @State private var rows: [Int: CGRect] = [:]
    @State private var sweep: Task<Void, Never>?
    @FocusState private var focused: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.stillFrame) private var stillFrame
    @Environment(\.welcomeLive) private var live

    static let cornerRadius = 20.0

    static let labels = [
        String(localized: "Maker"), String(localized: "Model"), String(localized: "Motherboard"), String(localized: "BIOS"),
        String(localized: "Drive"), String(localized: "Serial number"),
    ]
    static let truths = [
        String(localized: "Apple, actually"), String(localized: "A window on your Mac"),
        String(localized: "There isn’t one"), String(localized: "Firmware that comes with notvm"),
        String(localized: "A file on your Mac"), String(localized: "Made up"),
    ]

    /// The height of a row of one line.
    static let rowHeight = 28.0

    private var values: [String] {
        [plate.maker, plate.model, plate.board, plate.bios, Nameplate.drive(forDisk: Settings.newDisk), serial]
    }

    /// The rows, top to bottom; before they are laid out, where rows of one line would be.
    private var rowFrames: [CGRect] {
        Self.labels.indices.map { index in
            rows[index] ?? CGRect(x: 14, y: 14 + Double(index) * (Self.rowHeight + 0.5), width: size.width - 28,
                                  height: Self.rowHeight)
        }
    }

    var body: some View {
        let shown = shownLens, frames = rowFrames
        // The truth is laid over the names, so that it is given exactly their room, with the lens's shadow between.
        face(truth: false)
            .overlay {
                LensShape(lens: shown, rows: frames)
                    .fill(.black.opacity(0.3 * truthShown))
                    .blur(radius: 8)
                    .offset(y: 4)
                    .allowsHitTesting(false)
            }
            .overlay {
                face(truth: true)
                    .opacity(truthShown)
                    .mask { LensShape(lens: shown, rows: frames) }
            }
            .coordinateSpace(.named(Self.rowSpace))
        .overlay {
            LensRim(lens: shown, rows: frames, reduceTransparency: reduceTransparency)
                .opacity(truthShown)
                .allowsHitTesting(false)
        }
        .clipShape(.rect(cornerRadius: Self.cornerRadius))
        .welcomeGlass(.rect(cornerRadius: Self.cornerRadius))
        .overlay {
            RoundedRectangle(cornerRadius: Self.cornerRadius).strokeBorder(Color.accentColor, lineWidth: 2)
                .opacity(focused ? 0.8 : 0)
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
        .contentShape(.rect(cornerRadius: Self.cornerRadius))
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
        .onDisappear { sweep?.cancel() }
        .accessibilityElement(children: .contain)
        .accessibilityAction(named: Text("Show what’s underneath")) { revealed.toggle() }
    }

    private static let rowSpace = "nameplate"

    /// What is drawn: the lens as it is, or, in a picture, where it was asked to rest.
    private var shownLens: Lens {
        if stillFrame {
            if revealed { return Lens(row: Self.middleRow, open: 1, cover: 1) }
            if let restingRow { return Lens(row: Double(restingRow), open: 1) }
        }
        return lens
    }

    /// Between the third row and the fourth: where the truth grows from when no pointer is over the card.
    private static var middleRow: Double { Double(labels.count - 1) / 2 }

    /// The row under a height in the card, or the nearest.
    private func row(at y: Double) -> Int {
        let frames = rowFrames
        if let index = frames.firstIndex(where: { y >= $0.minY - 0.25 && y < $0.maxY + 0.25 }) { return index }
        return y < (frames.first?.minY ?? 0) ? 0 : frames.count - 1
    }

    /// One face of the card. Both faces hold both sets of words, the other face's hidden, so that every row is as tall
    /// on one as on the other and each truth lies exactly under the name it answers. The labels take the width of the
    /// longest, and the names the rest, so that every name is set at the same size; one too long for its row wraps.
    private func face(truth: Bool) -> some View {
        let ink = truth ? Color.white : Ink.primary(scheme)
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
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Self.rowSpace)) } action: { frame in
                        guard !truth else { return }
                        // The row runs the card's width, and is as tall as its name.
                        rows[index] = CGRect(x: 14, y: frame.minY, width: size.width - 28, height: frame.height)
                    }
                }
            }
        }
        .padding(14)
        .background {
            if truth { Self.truthGround(scheme) }
        }
        .accessibilityHidden(truth)
    }

    /// What the truth is written on. In light mode the website's ink, white words on near black. In dark mode a slab
    /// of white would glare on the night, so it is a deep violet going to blue, from the lens's own colours, that
    /// still stands apart from the grey glass of the names.
    @ViewBuilder
    static func truthGround(_ scheme: ColorScheme) -> some View {
        if scheme == .dark {
            LinearGradient(colors: [Color(hex: 0x2E2170), Color(hex: 0x15306E)], startPoint: .topLeading,
                           endPoint: .bottomTrailing)
        } else {
            Color(hex: 0x1D1D1F)
        }
    }

    private func hover(_ phase: HoverPhase) {
        switch phase {
        case .active(let point):
            sweep?.cancel()
            swept = true
            let over = row(at: point.y)
            if !inside {
                inside = true
                hovered = over
                if !revealed { appear(over: over, from: point.x) }
            } else if over != hovered {
                hovered = over
                if !revealed { glide(to: over) }
            }
        case .ended:
            inside = false
            guard !revealed else { return }
            if reduceMotion {
                // It fades away where it is, and only then is put away.
                withAnimation(.easeInOut(duration: 0.2), completionCriteria: .logicallyComplete) {
                    truthShown = 0
                } completion: {
                    guard !inside, !revealed else { return }
                    withTransaction(Transaction(animation: nil)) {
                        lens.open = 0
                        truthShown = 1
                    }
                }
                return
            }
            withAnimation(.spring(duration: 0.3, bounce: 0)) { lens.open = 0 }
        }
    }

    /// The lens swells into being over a row, from where the pointer came in; under Reduce Motion it fades in there,
    /// already its full size.
    private func appear(over row: Int, from x: Double) {
        if reduceMotion {
            withTransaction(Transaction(animation: nil)) {
                if lens.open < 1 { truthShown = 0 }
                lens.row = Double(row)
                lens.open = 1
                lens.cover = 0
            }
            withAnimation(.easeInOut(duration: 0.2)) { truthShown = 1 }
            return
        }
        if lens.open < 0.05 {
            withTransaction(Transaction(animation: nil)) {
                lens.row = Double(row)
                lens.origin = min(max(x / max(size.width, 1), 0), 1)
            }
        }
        withAnimation(reduceMotion ? nil : .spring(duration: 0.4, bounce: 0.25)) {
            lens.open = 1
            lens.row = Double(row)
        }
    }

    /// The lens moves to another row, at once under Reduce Motion.
    private func glide(to row: Int) {
        withAnimation(reduceMotion ? nil : .spring(duration: 0.32, bounce: 0.15)) { lens.row = Double(row) }
    }

    /// Covers the whole card with the truth, or goes back to being a lens, or to nothing.
    private func grow(_ open: Bool) {
        sweep?.cancel()
        if reduceMotion {
            // The lens takes its new size at once, unseen, and the truth fades in or out across the whole card.
            if open {
                withTransaction(Transaction(animation: nil)) {
                    truthShown = 0
                    lens.open = 1
                    lens.cover = 1
                }
                withAnimation(.easeInOut(duration: 0.2)) { truthShown = 1 }
            } else {
                withAnimation(.easeInOut(duration: 0.2), completionCriteria: .logicallyComplete) {
                    truthShown = 0
                } completion: {
                    guard !revealed else { return }
                    withTransaction(Transaction(animation: nil)) {
                        lens.cover = 0
                        lens.open = 0
                        truthShown = 1
                    }
                    // With the pointer still over the card, the lens comes back over its row by fading in, as it
                    // does whenever the pointer comes in.
                    if inside { appear(over: hovered, from: 0) }
                }
            }
            return
        }
        if open, lens.open < 0.05 {
            // With no lens to grow from, the truth grows from the middle of the card.
            withTransaction(Transaction(animation: nil)) {
                lens.row = Self.middleRow
                lens.origin = 0.5
            }
        }
        withAnimation(.spring(duration: 0.6, bounce: 0.1)) {
            if open {
                lens.open = 1
                lens.cover = 1
            } else {
                lens.cover = 0
                lens.open = inside ? 1 : 0
                if inside { lens.row = Double(hovered) }
            }
        }
    }

    /// Once in a welcome, the lens passes down the card by itself, row by row, to show that there is something to find
    /// under every name.
    private func sweepOnce() {
        guard !swept, !reduceMotion, !stillFrame, live else { return }
        swept = true
        sweep = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(500))
            guard !Task.isCancelled, !inside, !revealed else { return }
            appear(over: 0, from: size.width * 0.3)
            for row in 1..<Self.labels.count {
                try? await Task.sleep(for: .milliseconds(480))
                guard !Task.isCancelled, !inside else { return }
                glide(to: row)
            }
            try? await Task.sleep(for: .milliseconds(650))
            guard !Task.isCancelled, !inside, !revealed else { return }
            withAnimation(.spring(duration: 0.3, bounce: 0)) { lens.open = 0 }
        }
    }
}

/// The lens's edge, drawn rather than made of system glass: a coloured rim, a bright inner edge and a highlight along
/// its top. It fades as the lens grows to cover the card, which then needs no edge.
private struct LensRim: View, Animatable {
    var lens: Lens
    let rows: [CGRect]
    let reduceTransparency: Bool

    var animatableData: Lens.AnimatableData {
        get { lens.animatableData }
        set { lens.animatableData = newValue }
    }

    var body: some View {
        let blue = Color(red: 47 / 255, green: 155 / 255, blue: 1), pink = Color(red: 1, green: 95 / 255, blue: 162 / 255)
        GeometryReader { proxy in
            let (frame, radius) = lens.frame(rows: rows, in: CGRect(origin: .zero, size: proxy.size))
            let inner = frame.insetBy(dx: 1.5, dy: 1.5)
            ZStack {
                RoundedRectangle(cornerRadius: radius)
                    .stroke(LinearGradient(colors: [pink, Color(hex: 0x9A5BFF), blue], startPoint: .leading,
                                           endPoint: .trailing), lineWidth: 3)
                    .opacity(reduceTransparency ? 1 : 0.7)
                    .frame(width: frame.width, height: frame.height)
                    .position(x: frame.midX, y: frame.midY)
                // A bright inner edge, and light along the top, as on a drop of glass.
                RoundedRectangle(cornerRadius: max(radius - 1.5, 0))
                    .stroke(.white.opacity(0.5), lineWidth: 1)
                    .background {
                        RoundedRectangle(cornerRadius: max(radius - 1.5, 0))
                            .fill(LinearGradient(colors: [.white.opacity(0.14), .white.opacity(0)], startPoint: .top,
                                                 endPoint: .center))
                    }
                    .frame(width: max(inner.width, 0), height: max(inner.height, 0))
                    .position(x: inner.midX, y: inner.midY)
            }
        }
        .opacity(lens.open < 0.02 ? 0 : max(0, 1 - lens.cover * 1.6))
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
