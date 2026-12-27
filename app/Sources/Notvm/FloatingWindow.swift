import AppKit
import SwiftUI

/// The small window that floats over everything with one running machine's screen, as picture in picture does for a
/// film. It only shows: nothing is typed or clicked into the machine through it. One at a time, and only while asked for.
extension Library {
    /// Whether this machine's screen can be floated: one that runs and has a screen notvm can take pictures of.
    func canFloat(_ machine: Machine) -> Bool { running.contains(machine.id) && machine.hasControls }

    /// Float this machine's screen, in the place of any other.
    func float(_ id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }), canFloat(machine) else { return }
        floating = id
        showFloating(self)
    }

    func closeFloating() {
        guard floating != nil else { return }
        floating = nil
        hideFloating()
    }

    /// What the menus and the header's button do.
    func toggleFloating(_ id: UUID) {
        if floating == id { closeFloating() } else { float(id) }
    }

    /// Where the picture of the floating window is written: a file of its own.
    nonisolated static func floatingFile(of id: UUID) -> URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("notvm-float-\(id.uuidString).png")
    }

    /// How long until the next picture.
    nonisolated static func floatingInterval(underPressure: Bool) -> Duration { .seconds(underPressure ? 4 : 1) }
}

/// The panel itself. It does not make notvm the active app when clicked, and it is on every Space.
final class FloatingPanel: NSPanel {
    @MainActor private static var open: FloatingPanel?
    private var closing: @MainActor () -> Void = {}

    /// Whether any of it can be seen. No pictures are taken otherwise.
    @MainActor static var isSeen: Bool { open?.occlusionState.contains(.visible) == true }

    @MainActor
    static func show(_ library: Library) {
        let panel = open ?? FloatingPanel(library)
        open = panel
        panel.orderFrontRegardless()
    }

    @MainActor
    static func hide() {
        guard let panel = open else { return }
        open = nil
        // With its view gone, nothing goes on taking pictures.
        panel.contentView = nil
        panel.orderOut(nil)
    }

    @MainActor
    private init(_ library: Library) {
        super.init(contentRect: NSRect(x: 0, y: 0, width: 320, height: 230),
                   styleMask: [.titled, .closable, .resizable, .fullSizeContentView, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        closing = { [weak library] in library?.closeFloating() }
        title = String(localized: "Small Window")
        titleVisibility = .hidden
        titlebarAppearsTransparent = true
        for button: NSWindow.ButtonType in [.closeButton, .miniaturizeButton, .zoomButton] {
            standardWindowButton(button)?.isHidden = true
        }
        level = .floating
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        hidesOnDeactivate = false
        becomesKeyOnlyIfNeeded = true
        isMovableByWindowBackground = true
        isReleasedWhenClosed = false
        contentMinSize = NSSize(width: 220, height: 160)
        contentView = NSHostingView(rootView: FloatingView().environment(library))
        // The top right corner, out of the way, the first time; afterwards where it was left.
        if !setFrameUsingName("floating"), let screen = NSScreen.main?.visibleFrame {
            setFrameOrigin(NSPoint(x: screen.maxX - frame.width - 16, y: screen.maxY - frame.height - 16))
        }
        setFrameAutosaveName("floating")
    }

    // Escape, and Command-W while it has the keyboard.
    override func cancelOperation(_ sender: Any?) { closing() }
    override func performClose(_ sender: Any?) { closing() }
}

/// What the floating window shows: the machine's name and state, and its screen.
struct FloatingView: View {
    @Environment(Library.self) private var library
    /// A screen, and the pointer over it, for a picture of the app.
    var posed: NSImage?
    var posedHover = false
    @State private var live: LiveFrame?
    @State private var hovering = false
    @FocusState private var focused: Bool

    var body: some View {
        if let machine = library.machines.first(where: { $0.id == library.floating }) {
            content(of: machine)
        } else {
            // Nothing to show: the machine was removed.
            Color.black.onAppear { library.closeFloating() }
        }
    }

    private func content(of machine: Machine) -> some View {
        let running = library.running.contains(machine.id)
        let paused = library.statuses[machine.id]?.paused == true
        let state = library.stateWords(of: machine)
        let picture = posed ?? live?.picture(of: machine.id) ?? library.pictures[machine.id]
        let others = live?.others(of: machine.id) ?? []
        return VStack(spacing: 0) {
            // In the title bar's place, which is what the window is dragged by.
            HStack(spacing: 6) {
                Image(systemName: machine.symbolName)
                    .foregroundStyle(machine.accentColour?.colour ?? Color.secondary)
                Text(machine.name).font(.callout.weight(.semibold)).lineLimit(1)
                Text(state).font(.callout).foregroundStyle(.secondary).lineLimit(1)
            }
            .padding(.horizontal, 10)
            .frame(maxWidth: .infinity)
            .frame(height: 30)
            .accessibilityElement(children: .combine)
            ZStack {
                Color.black
                if let picture {
                    HStack(spacing: 4) {
                        let shown = [picture] + others
                        ForEach(shown.indices, id: \.self) {
                            Image(nsImage: shown[$0]).resizable().aspectRatio(contentMode: .fit)
                        }
                    }
                    .opacity(running && !paused ? 1 : 0.45)
                }
            }
            .contentShape(.rect)
            .onTapGesture { library.showWindow(of: machine.id) }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Picture of \(machine.name). View only.")
            .accessibilityAddTraits([.isImage, .isButton])
            .accessibilityAction { library.showWindow(of: machine.id) }
            .help("View only. Click to show the machine’s window.")
            .overlay(alignment: .bottom) { controls(for: machine, running: running, paused: paused) }
        }
        .ignoresSafeArea()
        .onHover { over in withAnimation(.fade) { hovering = over } }
        .task(id: "\(machine.id) \(running) \(paused)") { await watch(machine, running: running, paused: paused) }
    }

    /// Shown under the pointer; there for the keyboard and VoiceOver all along.
    private func controls(for machine: Machine, running: Bool, paused: Bool) -> some View {
        let shown = hovering || posedHover || focused
        return HStack(spacing: 8) {
            if running {
                Button(paused ? "Resume" : "Pause", systemImage: paused ? "play.fill" : "pause.fill") {
                    library.togglePause(machine.id)
                }
                .focused($focused)
                // Not to be let go on while it is being saved.
                .disabled(library.suspending.contains(machine.id))
            }
            Button("Close", systemImage: "xmark") { library.closeFloating() }
                .focused($focused)
        }
        .labelStyle(.iconOnly)
        .buttonStyle(OverScreenButtonStyle())
        .padding(8)
        // Never quite gone, which would take the buttons from VoiceOver with it.
        .opacity(shown ? 1 : 0.011)
    }

    /// One picture a second while the window can be seen, fewer when the Mac is hot or saving power, and once is enough
    /// of one that is paused.
    private func watch(_ machine: Machine, running: Bool, paused: Bool) async {
        guard running, posed == nil, !library.stillLife else { return }
        let file = Library.floatingFile(of: machine.id)
        defer { try? FileManager.default.removeItem(at: file) }
        // A screen on which nothing moved is not decoded and drawn again.
        var last: [Data]?
        while !Task.isCancelled {
            if FloatingPanel.isSeen,
               let taken = await library.screens(of: machine, width: 480, into: file, within: 1500), !Task.isCancelled {
                if taken != last, let frame = LiveFrame(machine: machine.id, files: taken) {
                    last = taken
                    live = frame
                }
                if paused, last != nil { return }
            }
            let pressed = CorePressure.isUnderPressure(thermal: ProcessInfo.processInfo.thermalState,
                                                       lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled)
            try? await Task.sleep(for: Library.floatingInterval(underPressure: pressed))
        }
    }
}

/// A round button over the machine's picture: a dark disc, not glass, which would be worked out again with each picture.
private struct OverScreenButtonStyle: ButtonStyle {
    @Environment(\.accessibilityReduceTransparency) private var opaque

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .foregroundStyle(.white.opacity(configuration.isPressed ? 0.6 : 1))
            .frame(width: 28, height: 28)
            .background(.black.opacity(opaque ? 1 : configuration.isPressed ? 0.9 : 0.72), in: .circle)
            .contentShape(.circle)
            .contentShape(.focusEffect, .circle)
            .contrastEdge(Circle(), color: .white)
    }
}
