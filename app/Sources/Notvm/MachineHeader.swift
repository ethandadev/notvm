import SwiftUI

/// The top of a machine's page: its screen, what it is doing, and everything that can be done to it now.
struct MachineHeader: View {
    @Environment(Library.self) private var library
    let machine: Machine
    /// In a window that is not tall, the header gives the settings below it room: a smaller screen, and no hardware line.
    var compact = false
    @State private var discarding = false
    @State private var offeringSSH = false
    @State private var narrow = false
    @State private var dropping = false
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
        HStack(alignment: .center, spacing: 22) {
            screen.frame(width: screenWidth, height: screenWidth * 0.625)
            // All the width that is left, so that the chips wrap and the buttons are cut only when they have to be.
            details.frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 20)
        .frame(height: compact ? 160 : 232)
        .onGeometryChange(for: Bool.self) { $0.size.width < 660 } action: { narrow = $0 }
        // Starting, stopping and pausing change what is here: it moves there, and does not jump.
        .animation(still ? nil : .flow, value: running)
        .animation(still ? nil : .flow, value: paused)
        .animation(still ? nil : .flow, value: suspended)
        // Files dropped on a running machine's header go to its Downloads, when it has the helper that takes them.
        .dropDestination(for: URL.self) { urls, _ in
            guard running, machine.hasControls else { return false }
            library.send(urls, to: machine.id)
            return true
        } isTargeted: { dropping = $0 && running && machine.hasControls }
        .overlay {
            if dropping {
                RoundedRectangle(cornerRadius: 14)
                    .strokeBorder(.tint, style: StrokeStyle(lineWidth: 2, dash: [6]))
                    .padding(4)
                    .overlay { Label("Drop to send to the machine", systemImage: "arrow.down.doc").font(.headline)
                        .padding(10).glassEffect(.regular, in: .capsule) }
                    .transition(.opacity)
                    .allowsHitTesting(false)
            }
        }
        .animation(still ? nil : .flow, value: dropping)
        // Behind the toolbar too, which has no title or background of its own on this page.
        .background { Glow(machine: machine).ignoresSafeArea(edges: .top) }
        .onAppear { if library.asked == .discardSavedState { discarding = true } }
        .confirmationDialog("Discard the saved state of “\(machine.name)”?", isPresented: $discarding) {
            Button("Discard", role: .destructive) { library.discardSavedState(of: machine) }
        } message: {
            Text("Anything not saved inside the machine is lost. This cannot be undone.")
        }
        .confirmationDialog("Set up SSH to “\(machine.name)”?", isPresented: $offeringSSH) {
            Button("Forward Port \(String(machine.sshPortToOffer))") {
                library.addSSHForward(to: machine)
            }
        } message: {
            Text("A port of this Mac, reachable from this Mac only, then leads to port 22 of the machine. The machine needs an SSH server running.")
        }
    }

    private var screen: some View {
        // The name is beside the screen, and the play button would cover it in a small one.
        ScreenPreview(machine: machine, named: false)
            .overlay {
                if !running, machine.template != true {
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
                    .transition(.scale(scale: 0.6).combined(with: .opacity))
                }
            }
            .tilts()
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    if let accent = machine.accentColour ?? (machine.glyph == nil ? nil : MachineLook.accent("graphite")) {
                        Image(systemName: machine.symbolName)
                            .font(.title2)
                            .foregroundStyle(accent.colour)
                            .accessibilityHidden(true)
                    }
                    Text(machine.name).font(.largeTitle.bold()).lineLimit(1)
                }
                status
            }
            // A macOS machine says nothing of its use, so its hardware is shown while it runs too.
            if compact {
                // One small line, so that the hardware is seen in a window of the usual size too.
                if !(running && machine.hasControls) { Specs(machine: machine, line: true) }
            } else if running && machine.hasControls {
                Graphs(machine: machine).transition(.rise)
            } else {
                Specs(machine: machine).transition(.rise)
            }
            actions
            if running && machine.hasControls { tools.transition(.rise) }
        }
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
            } else if running {
                Image(systemName: paused ? "pause.fill" : "circle.fill")
                    .font(.system(size: 9))
                    .foregroundStyle(paused ? .orange : .green)
                    .contentTransition(.symbolEffect(.replace))
                    .accessibilityHidden(true)
                Text(paused ? "Paused" : "Running")
                if let since = library.since[machine.id] {
                    Text("·").accessibilityHidden(true)
                    Text(since, style: .timer).monospacedDigit()
                }
                if let recording {
                    Text("·").accessibilityHidden(true)
                    Image(systemName: "record.circle.fill")
                        .foregroundStyle(.red)
                        .symbolEffect(.pulse, isActive: !still)
                        .accessibilityHidden(true)
                    Text("Recording \(recording.since, style: .timer)").monospacedDigit()
                    Button("Stop") { library.stopRecording(of: machine.id) }
                        .buttonStyle(.link)
                        .help("Stop filming the screen and show the film in the Finder")
                }
            } else {
                Image(systemName: suspended ? "moon.zzz.fill" : "power")
                    .foregroundStyle(suspended ? Color.indigo : Color.secondary)
                    .accessibilityHidden(true)
                Text(suspended ? "Suspended. Resume carries on where it was." : "Stopped")
            }
        }
        .font(.callout)
        // Stronger than secondary, to be read over the glow of the screen.
        .foregroundStyle(.primary.opacity(0.75))
    }

    private var actions: some View {
        GlassEffectContainer(spacing: 8) {
            HStack(spacing: 8) {
                if running {
                    Button("Show Window", systemImage: "macwindow") { library.showWindow(of: machine.id) }
                        .buttonStyle(.glassProminent)
                        .glassEffectID("main", in: glass)
                    if machine.hasControls {
                        Button(paused ? "Resume" : "Pause", systemImage: paused ? "play.fill" : "pause.fill") {
                            library.togglePause(machine.id)
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.glass)
                        .help(paused ? "Resume" : "Pause")
                        .contentTransition(.symbolEffect(.replace))
                        .disabled(suspending)
                        Button("Suspend", systemImage: "moon.zzz") { library.suspend(machine.id) }
                            .labelStyle(.iconOnly)
                            .buttonStyle(.glass)
                            .disabled(machine.disposable == true || suspending)
                            .help("Save the machine as it is and stop it")
                    }
                    Menu("Power", systemImage: "power") {
                        Button("Shut Down") { library.shutDown(machine.id) }
                        Button("Force Stop…") { library.stopping = machine.id }
                    }
                    .menuStyle(.button)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.glass)
                    .fixedSize()
                    .disabled(suspending)
                } else {
                    if machine.template == true {
                        Button("New Machine from Template", systemImage: "plus.square.on.square") {
                            Task { await library.duplicateAnnounced(machine) }
                        }
                        .buttonStyle(.glassProminent)
                        .glassEffectID("main", in: glass)
                        .disabled(busy)
                    } else {
                        Button(suspended ? "Resume" : "Start", systemImage: "play.fill") { library.start(machine) }
                            .buttonStyle(.glassProminent)
                            .glassEffectID("main", in: glass)
                            .disabled(busy)
                    }
                    if suspended {
                        Button("Discard Saved State…") { discarding = true }
                            .buttonStyle(.glass)
                            .help("Start afresh next time, losing what was not saved in the machine")
                    }
                }
            }
            // In a narrow window the large ones do not all fit, and the first would be cut short.
            .controlSize(narrow ? .regular : .large)
        }
    }

    /// The smaller things done to a running machine.
    private var tools: some View {
        HStack(spacing: 4) {
            tool("Enter Immersive Mode. \(machine.immersiveChoices().shortcut(.immersive).label) brings the Mac back.",
                 "arrow.up.left.and.arrow.down.right", disabled: paused) { library.enterImmersive(machine.id) }
            tool("Type Clipboard into Machine", "list.clipboard", disabled: paused) {
                library.typeClipboard(into: machine.id)
            }
            // Not the Mac's Command symbol: this is a PC's chord.
            tool("Send Control-Alt-Delete", "keyboard", disabled: paused) { library.sendControlAltDelete(machine.id) }
            tool("Copy Screenshot", "doc.on.doc") { library.copyScreenshot(of: machine.id) }
            tool("Save Screenshot…", "camera") { library.saveScreenshot(of: machine.id) }
            if recording != nil {
                tool("Stop Recording the Screen", "stop.circle") { library.stopRecording(of: machine.id) }
            } else {
                Menu {
                    Button("Record the Screen…") { library.startRecording(of: machine.id, sound: false) }
                    Button("Record the Screen with Sound…") { library.startRecording(of: machine.id, sound: true) }
                } label: {
                    Image(systemName: "record.circle").frame(width: 30, height: 24).contentShape(.rect)
                }
                .menuStyle(.button)
                .menuIndicator(.hidden)
                .fixedSize()
                .disabled(paused)
                .help("Film the machine’s screen")
                .accessibilityLabel("Record the screen")
            }
            if machine.canForwardPorts {
                if machine.sshPort != nil {
                    tool("Copy ssh Command", "doc.on.clipboard") { library.copySSHCommand(of: machine) }
                    tool("Open ssh in Terminal", "terminal") { library.openSSH(of: machine) }
                } else {
                    tool("Set Up SSH…", "terminal") { offeringSSH = true }
                }
            }
        }
        .buttonStyle(.borderless)
    }

    private func tool(
        _ title: LocalizedStringKey, _ image: String, disabled: Bool = false, action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: image).frame(width: 30, height: 24).contentShape(.rect)
        }
        .disabled(disabled)
        .help(title)
        .accessibilityLabel(title)
    }
}

/// The hardware of a machine that is off, at a glance.
private struct Specs: View {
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
            .transition(.rise)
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
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(.quaternary.opacity(0.6), in: .capsule)
    }
}

/// The last minute of processor and memory use.
private struct Graphs: View {
    @Environment(Library.self) private var library
    let machine: Machine

    var body: some View {
        let history = library.history[machine.id] ?? []
        let now = library.usage[machine.id]
        HStack(spacing: 10) {
            graph("Processor", value: now.map { "\(Int(($0.cores * 100 / Double(max(1, machine.cpus))).rounded()))%" },
                  points: history.map { min(1, $0.cores / Double(max(1, machine.cpus))) }, colour: .blue)
            graph("Memory", value: now.map { DiskSpace.capacity(Int64($0.memory)) },
                  points: history.map { min(1, Double($0.memory) / Double(UInt64(max(1, machine.memoryGB)) << 30)) },
                  colour: .purple)
        }
    }

    private func graph(_ title: LocalizedStringKey, value: String?, points: [Double], colour: Color) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline) {
                Text(title).font(.caption).foregroundStyle(.primary.opacity(0.75))
                Spacer(minLength: 4)
                Text(value ?? "–")
                    .font(.callout.weight(.semibold).monospacedDigit())
                    .lineLimit(1)
            }
            // Drawn by hand: a chart framework costs far more than two small lines are worth, every second.
            ZStack {
                Sparkline(points: points, closed: true).fill(colour.gradient.opacity(0.3))
                Sparkline(points: points, closed: false)
                    .stroke(colour, style: StrokeStyle(lineWidth: 1.5, lineJoin: .round))
            }
            .frame(height: 34)
            .accessibilityHidden(true)
        }
        .padding(10)
        // Narrower in a narrow window, where two of the full width would not fit.
        .frame(minWidth: 120, maxWidth: 156)
        .background(.quaternary.opacity(0.45), in: .rect(cornerRadius: 12))
        .accessibilityElement(children: .combine)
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

    var body: some View {
        // Nothing behind the words where the Mac is asked to make them stand out.
        if !opaque && contrast != .increased {
            let dark = scheme == .dark
            ZStack {
                if let picture {
                    // A handful of pixels stretched over the header is already as soft as any blur, and costs nothing.
                    let colours = picture.shrunk(to: CGSize(width: 8, height: 5))
                    // On white, a dark screen would turn the header a flat grey: it is lifted and kept faint, and one
                    // that is all but black, which gives no light, is hardly drawn at all.
                    Image(nsImage: colours)
                        .resizable()
                        .interpolation(.high)
                        .brightness(dark ? 0 : 0.25)
                        .saturation(dark ? 1 : 1.3)
                        .opacity(live ? (dark ? 0.5 : 0.26) : (dark ? 0.24 : 0.14))
                        .opacity(dark ? 1 : min(1, colours.lightness * 8))
                } else {
                    LinearGradient(colors: [machine.tint.opacity(0.22), .clear], startPoint: .topLeading, endPoint: .bottomTrailing)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .clipped()
            .mask { LinearGradient(colors: [.black, .clear], startPoint: .center, endPoint: .bottom) }
            .animation(still ? nil : .smooth(duration: 0.8), value: live)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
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
