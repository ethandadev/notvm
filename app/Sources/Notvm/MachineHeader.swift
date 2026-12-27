import SwiftUI

/// The top of a machine's page: its screen, what it is doing, and everything that can be done to it now.
struct MachineHeader: View {
    @Environment(Library.self) private var library
    let machine: Machine
    /// In a window that is not tall, the header gives the settings below it room: a smaller screen, and no hardware line.
    var compact = false
    @State private var discarding = false
    @State private var narrow = false
    private var recordings: Recordings { Recordings.shared }
    private var recording: Recordings.Take? { running ? recordings.active[machine.id] : nil }
    private var screenWidth: CGFloat { compact ? (narrow ? 128 : 160) : (narrow ? 190 : 272) }
    @Namespace private var glass
    @Environment(\.accessibilityReduceMotion) private var still

    private var running: Bool { library.running.contains(machine.id) }
    private var paused: Bool { library.statuses[machine.id]?.paused == true }
    private var suspended: Bool { library.isSuspended(machine) }
    private var suspending: Bool { library.suspending.contains(machine.id) }
    private var busy: Bool { library.busy.contains(machine.id) }

    var body: some View {
        // One layout of a fixed height: what changes inside it every second must not set the settings below to being
        // laid out again.
        HStack(alignment: .center, spacing: 24) {
            screen.frame(width: screenWidth, height: screenWidth * 0.625)
            // All the width that is left, so that the chips wrap and nothing is cut before it has to be.
            details.frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 20)
        .frame(height: compact ? 160 : 232)
        .onGeometryChange(for: Bool.self) { $0.size.width < 660 } action: { narrow = $0 }
        // Starting, stopping and pausing change what is here: it moves there, and does not jump.
        .animation(.moves(still: still), value: phase)
        // Behind the toolbar too, which has no title or background of its own on this page.
        .background { Glow(machine: machine).ignoresSafeArea(edges: .top) }
        .onAppear { if library.asked == .discardSavedState { discarding = true } }
        .confirmationDialog("Discard the saved state of “\(machine.name)”?", isPresented: $discarding) {
            Button("Discard", role: .destructive) { library.discardSavedState(of: machine) }
        } message: {
            Text("Anything not saved inside the machine is lost. This cannot be undone.")
        }
    }

    private var screen: some View {
        // The name is beside the screen, and the play button would cover it in a small one.
        ScreenPreview(machine: machine, named: false)
            .overlay {
                // Not on a small picture, which it would hide, with Start right beside it.
                if !running, !compact, machine.template != true {
                    Button {
                        library.start(machine)
                    } label: {
                        Image(systemName: "play.fill")
                            .font(.system(size: 24))
                            .frame(width: 62, height: 62)
                            .contentShape(.circle)
                    }
                    .buttonStyle(.plain)
                    .glassEffect(.regular.interactive(), in: .circle)
                    .disabled(busy)
                    .help(suspended ? "Resume" : "Start")
                    .accessibilityLabel(suspended ? "Resume \(machine.name)" : "Start \(machine.name)")
                    .transition(.moving(.scale(scale: 0.6).combined(with: .opacity), still: still))
                }
            }
            .tilts()
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: compact ? 12 : 16) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    if let accent = machine.accentColour ?? (machine.glyph == nil ? nil : MachineLook.accent("graphite")) {
                        Image(systemName: machine.symbolName)
                            .font(.title2)
                            .foregroundStyle(accent.colour)
                            .accessibilityHidden(true)
                    }
                    Text(machine.name).font(.largeTitle.bold()).lineLimit(1)
                        .minimumScaleFactor(0.7)
                        .truncationMode(.tail)
                        .help(machine.name)
                        // VoiceOver reads the whole name as it is, and would read the tip after it.
                        .accessibilityHint("")
                        .accessibilityAddTraits(.isHeader)
                }
                status
            }
            // A macOS machine says nothing of its use, so its hardware is shown while it runs too.
            if compact {
                // One small line, so that the hardware is seen in a window of the usual size too.
                if !(running && machine.hasControls) { Specs(machine: machine, line: true) }
            } else if running && machine.hasControls {
                Graphs(machine: machine).transition(.moving(.rise, still: still))
            } else {
                Specs(machine: machine).transition(.moving(.rise, still: still))
            }
            actions
        }
    }

    /// What the status line and the buttons turn on. Not the time, which moves every second.
    private struct Phase: Equatable {
        var running, paused, suspended, suspending, recording: Bool
        var activity: String?
        /// Set while restarting: whether a snapshot is taken on the way.
        var restart: Bool?
    }

    private var phase: Phase {
        Phase(running: running, paused: paused, suspended: suspended, suspending: suspending,
              recording: recording != nil, activity: library.activity[machine.id],
              restart: library.restarts[machine.id]?.snapshot)
    }

    /// What the machine is doing. The colour is on the symbol only, where it need not be read.
    private var status: some View {
        HStack(spacing: 6) {
            if suspending {
                ProgressView().controlSize(.small)
                Text("Suspending…")
            } else if let activity = library.activity[machine.id] {
                ProgressView().controlSize(.small)
                Text(activity)
            } else if let restart = library.restarts[machine.id] {
                ProgressView().controlSize(.small)
                Text(restart.snapshot ? "Shutting down to take a snapshot…" : "Shutting down to restart…")
            } else if running {
                Image(systemName: paused ? "pause.fill" : "circle.fill")
                    .font(.system(size: 9))
                    .foregroundStyle(paused ? .orange : .green)
                    .contentTransition(.symbolEffect(.replace))
                    .accessibilityHidden(true)
                Text(paused ? "Paused" : "Running")
                if let minutes = library.minutesOn(machine.id) {
                    Text("·").accessibilityHidden(true)
                    Text("On for \(UsedTime.words(minutes: minutes))").monospacedDigit()
                }
                if let recording {
                    Text("·").accessibilityHidden(true)
                    Image(systemName: "record.circle.fill")
                        .foregroundStyle(.red)
                        .accessibilityHidden(true)
                    Text("Recording \(recording.since, style: .timer)").monospacedDigit()
                    Button("Stop") { library.stopRecording(of: machine.id) }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        .help("Stop filming the screen and show the film in the Finder")
                }
            } else {
                Image(systemName: suspended ? "moon.zzz.fill" : "power")
                    .foregroundStyle(suspended ? Color.indigo : Color.secondary)
                    .accessibilityHidden(true)
                Text(suspended ? "Suspended. Resume carries on where it was." : "Off")
            }
        }
        .font(.callout)
        .lineLimit(1)
        // The same height with a spinner or a button in it, so that the rows under it stay put.
        .frame(height: 20)
        // Stronger than secondary, to be read over the glow of the screen.
        .foregroundStyle(.primary.opacity(0.85))
        .contentTransition(.opacity)
        .animation(still ? .fade : .flow, value: phase)
    }

    private var actions: some View {
        // Each glass button has a name, so that one capsule splits into the group as a machine starts, and merges again.
        let morph: GlassEffectTransition = still ? .identity : .matchedGeometry
        return GlassEffectContainer(spacing: 8) {
            HStack(spacing: 8) {
                if running {
                    Button { library.showWindow(of: machine.id) } label: {
                        Label("Show Window", systemImage: "macwindow").modifier(WhiteOnBlue())
                    }
                        .buttonStyle(.glassProminent)
                        .glassEffectID("main", in: glass)
                    if machine.hasControls {
                        Button {
                            library.togglePause(machine.id)
                        } label: {
                            symbol(paused ? "Resume" : "Pause", paused ? "play.fill" : "pause.fill")
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.glass)
                        .buttonBorderShape(.circle)
                        .glassEffectID("pause", in: glass)
                        .glassEffectTransition(morph)
                        .help(paused ? "Resume" : "Pause")
                        .contentTransition(.symbolEffect(.replace))
                        .disabled(suspending)
                        Button {
                            library.suspend(machine.id)
                        } label: {
                            symbol("Suspend", "moon.zzz")
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.glass)
                        .buttonBorderShape(.circle)
                        .glassEffectID("suspend", in: glass)
                        .glassEffectTransition(morph)
                        .disabled(machine.disposable == true || suspending)
                        .help("Save the machine as it is and stop it")
                    }
                    Menu {
                        Button("Shut Down") { library.shutDown(machine.id) }
                        if library.offersRestart(machine) {
                            Button("Restart…") { library.restartAsked = Restart.Request(machine: machine.id) }
                                .disabled(!library.canRestart(machine))
                        }
                        Button("Force Stop…") { library.stopping = machine.id }
                    } label: {
                        // A plain button's label dims less than a glass button's: the three are to look off alike.
                        symbol("Power", "power").frame(width: 36, height: 36).contentShape(.circle)
                            .opacity(suspending ? 0.6 : 1)
                    }
                    // A menu does not grow with the size of the controls, and the glass style leaves it small and flat:
                    // its circle is made here, as high as the buttons beside it.
                    .menuStyle(.button)
                    .menuIndicator(.hidden)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.plain)
                    .glassEffect(.regular.interactive(), in: .circle)
                    .glassEffectID("power", in: glass)
                    .glassEffectTransition(morph)
                    .fixedSize()
                    .help("Shut down, restart or force stop")
                    .accessibilityLabel("Power")
                    .disabled(suspending)
                } else {
                    if machine.template == true {
                        Button { Task { await library.duplicateAnnounced(machine) } } label: {
                            Label("New Machine from Template", systemImage: "plus.square.on.square")
                                .modifier(WhiteOnBlue())
                        }
                        .buttonStyle(.glassProminent)
                        .glassEffectID("main", in: glass)
                        .disabled(busy)
                    } else {
                        Button { library.start(machine) } label: {
                            Label(suspended ? "Resume" : "Start", systemImage: "play.fill").modifier(WhiteOnBlue())
                        }
                            .buttonStyle(.glassProminent)
                            .glassEffectID("main", in: glass)
                            .disabled(busy)
                    }
                    if suspended {
                        Button("Discard Saved State…") { discarding = true }
                            .buttonStyle(.glass)
                            .glassEffectID("discard", in: glass)
                            .glassEffectTransition(morph)
                            .help("Start afresh next time, losing what was not saved in the machine")
                    }
                }
            }
            // As high as the glass of the toolbar, at every width.
            .controlSize(.extraLarge)
        }
    }

    /// The symbol of a round button, all of one size so that the circles are equal, with the name VoiceOver reads.
    private func symbol(_ title: LocalizedStringKey, _ image: String) -> some View {
        Label {
            Text(title)
        } icon: {
            Image(systemName: image).frame(width: 16, height: 16)
        }
    }
}

/// The hardware of a machine that is off, at a glance.
private struct Specs: View {
    @Environment(\.accessibilityReduceMotion) private var still
    let machine: Machine
    /// Plain text on a single line, for a header with little height.
    var line = false

    var body: some View {
        let space = DiskSpace(machine.disk)
        if line {
            HStack(spacing: 6) {
                Text("\(machine.cpus) cores")
                Text("·").accessibilityHidden(true)
                Text("\(machine.memoryGB) GB memory")
                Text("·").accessibilityHidden(true)
                Text("\(String(machine.width)) × \(String(machine.height))")
                if let space {
                    Text("·").accessibilityHidden(true)
                    Text("\(DiskSpace.format(space.used)) on disk")
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .minimumScaleFactor(0.8)
            .accessibilityElement(children: .combine)
            .transition(.moving(.rise, still: still))
        } else {
            chips(space)
        }
    }

    @ViewBuilder private func chips(_ space: DiskSpace?) -> some View {
        let first = Group {
            chip("cpu", "\(machine.cpus) cores")
            chip("memorychip", "\(machine.memoryGB) GB memory")
        }
        let second = Group {
            chip("display", "\(String(machine.width)) × \(String(machine.height))")
            if let space {
                chip("internaldrive", "\(DiskSpace.format(space.used)) on disk")
            }
        }
        // On one line where there is room, otherwise two and two, so that none is left alone. Evenly spaced, however
        // long each one is: in columns, a short one left a gap.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) { first; second }
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) { first }
                HStack(spacing: 8) { second }
            }
            Flow(spacing: 8, alignment: .leading) { first; second }
        }
    }

    private func chip(_ image: String, _ text: LocalizedStringKey) -> some View {
        Label(text, systemImage: image)
            .font(.callout)
            .lineLimit(1)
            .padding(.horizontal, Space.medium)
            .padding(.vertical, Space.tight)
            .background(.quaternary.opacity(0.6), in: .capsule)
            .contrastEdge(Capsule(style: .circular))
    }
}

/// The last minute of processor and memory use.
struct Graphs: View {
    @Environment(Library.self) private var library
    let machine: Machine
    /// Where a click on a figure puts it.
    var pasteboard = NSPasteboard.general

    var body: some View {
        let history = library.history[machine.id] ?? []
        let now = library.usage[machine.id]
        HStack(spacing: 24) {
            UsageGraph(title: String(localized: "Processor"),
                       value: now.map { "\(Int(($0.cores * 100 / Double(max(1, machine.cpus))).rounded()))%" },
                       points: history.map { min(1, $0.cores / Double(max(1, machine.cpus))) }, colour: .blue,
                       pasteboard: pasteboard)
            UsageGraph(title: String(localized: "Memory"),
                       value: now.map { DiskSpace.capacity(Int64($0.memory)) },
                       points: history.map { min(1, Double($0.memory) / Double(UInt64(max(1, machine.memoryGB)) << 30)) },
                       colour: .purple, pasteboard: pasteboard)
        }
    }
}

/// One figure of a running machine over the line of its last minute. A click copies the figure.
struct UsageGraph: View {
    let title: String
    let value: String?
    let points: [Double]
    let colour: Color
    var pasteboard = NSPasteboard.general
    var copied = false

    var body: some View {
        CopyFigure(title, figure: value, pasteboard: pasteboard, copied: copied) { copied in
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline) {
                    Text(title).font(.caption).foregroundStyle(.primary.opacity(0.85))
                    Spacer(minLength: 4)
                    CopiedFigure(figure: value ?? "–", copied: copied)
                }
                // Drawn by hand: a chart framework costs far more than two small lines are worth, every second.
                ZStack {
                    Sparkline(points: points, closed: true).fill(colour.gradient.opacity(0.3))
                    Sparkline(points: points, closed: false)
                        .stroke(colour, style: StrokeStyle(lineWidth: 1.5, lineJoin: .round))
                }
                .frame(height: 24)
                .accessibilityHidden(true)
            }
            // Narrower in a narrow window, where two of the full width would not fit.
            .frame(minWidth: 112, maxWidth: 160)
        }
    }
}

/// A line through the last minute's values, each from 0 to 1, the newest at the right edge, so that a young machine's
/// line grows from there.
private struct Sparkline: Shape {
    let points: [Double]
    let closed: Bool

    func path(in rect: CGRect) -> Path {
        var path = Path()
        guard points.count > 1 else { return path }
        let step = rect.width / CGFloat(Library.historyLength - 1)
        let start = rect.maxX - step * CGFloat(points.count - 1)
        for (index, value) in points.enumerated() {
            let point = CGPoint(x: start + step * CGFloat(index), y: rect.maxY - rect.height * CGFloat(value))
            if index == 0 { path.move(to: point) } else { path.addLine(to: point) }
        }
        if closed {
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
            path.addLine(to: CGPoint(x: start, y: rect.maxY))
            path.closeSubpath()
        }
        return path
    }
}

/// The colours of the machine's screen, spilling out behind the header as light does around a display.
private struct Glow: View {
    @Environment(Library.self) private var library
    let machine: Machine
    private var picture: NSImage? { library.pictures[machine.id] }
    private var live: Bool { library.running.contains(machine.id) && library.statuses[machine.id]?.paused != true }
    @Environment(\.accessibilityReduceTransparency) private var opaque
    @Environment(\.accessibilityReduceMotion) private var still
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast
    /// The picture in a handful of pixels, made away from the main thread as each new one comes.
    @State private var shrunk: NSImage?

    var body: some View {
        // Nothing behind the words where the Mac is asked to make them stand out.
        if !opaque && contrast != .increased {
            let dark = scheme == .dark
            ZStack {
                if let picture {
                    // A handful of pixels stretched over the header is already as soft as any blur, and costs nothing.
                    // A picture of the app does not wait for the task below.
                    if let colours = shrunk ?? (library.stillLife ? picture.shrunk(to: Self.few) : nil) {
                        // On white, a dark screen would turn the header a flat grey: it is lifted and kept faint, and
                        // one that is all but black, which gives no light, is hardly drawn at all.
                        Image(nsImage: colours)
                            .resizable()
                            .interpolation(.high)
                            .brightness(dark ? 0 : 0.25)
                            .saturation(dark ? 2 : 1.3)
                            // Faint in dark mode, where the words over it are light and a white screen would wash them
                            // out.
                            .opacity(live ? (dark ? 0.16 : 0.26) : (dark ? 0.1 : 0.14))
                            .opacity(dark ? 1 : min(1, colours.lightness * 8))
                    }
                } else {
                    LinearGradient(colors: [machine.tint.opacity(0.22), .clear], startPoint: .topLeading, endPoint: .bottomTrailing)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .clipped()
            .mask { LinearGradient(colors: [.black, .clear], startPoint: .center, endPoint: .bottom) }
            .animation(.moves(.settle, still: still), value: live)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            .task(id: picture.map(ObjectIdentifier.init)) {
                guard let picture else {
                    shrunk = nil
                    return
                }
                let small = await Task.detached { picture.shrunk(to: Self.few) }.value
                if !Task.isCancelled { shrunk = small }
            }
        }
    }

    nonisolated private static var few: CGSize { CGSize(width: 8, height: 5) }
}

extension NSImage {
    /// A copy of so many pixels.
    func shrunk(to size: CGSize) -> NSImage {
        guard let context = CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8,
                                      bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
              let full = cgImage(forProposedRect: nil, context: nil, hints: nil) else { return self }
        context.interpolationQuality = .medium
        context.draw(full, in: CGRect(origin: .zero, size: size))
        return context.makeImage().map { NSImage(cgImage: $0, size: size) } ?? self
    }

    /// How light the picture is on the whole, from 0 for black to 1 for white. It reads every pixel: for small ones.
    var lightness: Double {
        guard let image = cgImage(forProposedRect: nil, context: nil, hints: nil) else { return 1 }
        let pixels = NSBitmapImageRep(cgImage: image)
        var sum = 0.0
        for x in 0..<pixels.pixelsWide {
            for y in 0..<pixels.pixelsHigh {
                guard let colour = pixels.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB) else { continue }
                sum += 0.2126 * colour.redComponent + 0.7152 * colour.greenComponent + 0.0722 * colour.blueComponent
            }
        }
        return sum / Double(max(1, pixels.pixelsWide * pixels.pixelsHigh))
    }
}

extension Machine {
    var tint: Color {
        if let accentColour { return accentColour.colour }
        return switch system {
        case .windows: .blue
        case .macos: .gray
        case .linux: .indigo
        case .custom: .teal
        }
    }
}

/// The words of a blue glass button in white. The glass mixes its own colour into them, which leaves them a pale cyan
/// that is hard to read. A button that is off, or in a window behind another, is not blue and keeps the system's colour.
private struct WhiteOnBlue: ViewModifier {
    @Environment(\.appearsActive) private var active
    @Environment(\.isEnabled) private var enabled

    func body(content: Content) -> some View {
        content.foregroundStyle(active && enabled ? AnyShapeStyle(.white) : AnyShapeStyle(.foreground))
    }
}
