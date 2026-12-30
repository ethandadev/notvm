import AppKit
import SwiftUI

/// The large look at a machine's screen that Space opens, as Quick Look does for a file.
struct Preview: Equatable {
    var machine: UUID
    /// The machines the arrows go through, in the order of the list it was opened from.
    let order: [UUID]

    /// The machine `step` places on, round the ends, among those still there.
    func moved(_ step: Int, having ids: Set<UUID>) -> Preview {
        let left = order.filter(ids.contains)
        guard let place = left.firstIndex(of: machine), !left.isEmpty else { return self }
        var moved = self
        moved.machine = left[((place + step) % left.count + left.count) % left.count]
        return moved
    }
}

/// A picture just taken of a running machine's screen, and whose it is: the views that show one go on to another
/// machine without starting over, and must not show one machine's screen under another's name.
struct LiveFrame {
    let machine: UUID
    let picture: NSImage
    /// The monitors beside the first, in order.
    var others: [NSImage] = []

    func picture(of id: UUID) -> NSImage? { machine == id ? picture : nil }

    func others(of id: UUID) -> [NSImage] { machine == id ? others : [] }
}

extension LiveFrame {
    /// The pictures in the files of a machine's monitors, the first first; `nil` if the first is none.
    init?(machine: UUID, files: [Data]) {
        guard let picture = files.first.flatMap(NSImage.init(data:)) else { return nil }
        self.init(machine: machine, picture: picture, others: files.dropFirst().compactMap(NSImage.init(data:)))
    }
}

extension Library {
    /// Open the large preview of a machine. The arrows go through `order`, or else through the machines with the
    /// pinned ones first, as the sidebar lists them.
    func preview(_ id: UUID, among order: [UUID]? = nil) {
        let listed = order ?? (machines.filter { $0.pinned == true } + machines.filter { $0.pinned != true }).map(\.id)
        // What had the keyboard gets it back when the preview closes.
        // Opened from the palette, it keeps what had the keyboard before the palette.
        if previewing == nil && keyboardWasAt == nil { keyboardWasAt = NSApp?.keyWindow?.firstResponder }
        showingPalette = false
        previewing = Preview(machine: id, order: listed.contains(id) ? listed : [id])
    }

    /// What the large preview and the small window say a machine is doing.
    func stateWords(of machine: Machine) -> String {
        let state = MachineState(running: running.contains(machine.id), paused: statuses[machine.id]?.paused == true,
                                 suspended: isSuspended(machine), template: false)
        return state.said(suspending: suspending.contains(machine.id))
    }

    /// What the Machine menu acts on: the machine the preview shows while it is open, or else the selected one.
    var commandTarget: Machine? {
        guard let previewing else { return selected }
        return machines.first { $0.id == previewing.machine }
    }

    func movePreview(_ step: Int) {
        guard let next = previewing?.moved(step, having: Set(machines.map(\.id))),
              let name = machines.first(where: { $0.id == next.machine })?.name else { return }
        previewing = next
        AccessibilityNotification.Announcement(name).post()
    }

    func closePreview() {
        guard previewing != nil else { return }
        previewing = nil
        let responder = keyboardWasAt as? NSView
        keyboardWasAt = nil
        // Once the preview has given the keyboard up.
        DispatchQueue.main.async { responder?.window?.makeFirstResponder(responder) }
    }

    /// Take the screen of each of a running machine's monitors at full size, by way of `file`, and give the files'
    /// bytes. Nothing is taken for a main window that cannot be seen, where the preview is: the app as a whole may
    /// still be, by the small window.
    func look(at machine: Machine, into file: URL) async -> [Data]? {
        guard mainWindowShown() else { return nil }
        return await screens(of: machine, width: 0, into: file, within: 2000)
    }

    /// A picture of each of a running machine's monitors, the first first, no wider than `width` or at full size if it
    /// is 0. The first's is written to `file`, and the others' beside it, only until they are read, away from the main
    /// thread. `nil` without the first; a machine started with fewer monitors than it is now set to have gives those
    /// it has.
    func screens(of machine: Machine, width: Int, into file: URL, within: Int32) async -> [Data]? {
        var taken: [Data] = []
        for number in 0..<machine.monitorCount {
            let to = number == 0 ? file : file.deletingPathExtension().appendingPathExtension("\(number).png")
            let which = number == 0 ? "" : "monitor=\(number) "
            // Also of one that was refused or took too long, which may have been written all the same.
            defer { if number > 0 { try? FileManager.default.removeItem(at: to) } }
            shotAsked(to, of: machine)
            guard await control(machine.disk, "screenshot \(which)\(width) \(to.path)", within) == "ok" else {
                shotUnanswered(to, of: machine)
                break
            }
            let data = await Task.detached { try? Data(contentsOf: to) }.value
            guard let data else { break }
            taken.append(data)
        }
        return taken.isEmpty ? nil : taken
    }

    /// When the last picture of a machine's screen was taken.
    func pictureDate(of id: UUID) -> Date? {
        (try? FileManager.default.attributesOfItem(atPath: picture(of: id).path))?[.modificationDate] as? Date
    }
}

/// The preview over the window: a running machine's screen as it is now, or the last one seen of a machine that is off.
struct LargePreview: View {
    @Environment(Library.self) private var library
    let preview: Preview
    /// A screen and when it was seen, for a picture of the app.
    var posed: (picture: NSImage?, seen: Date?)?
    @State private var live: LiveFrame?
    @FocusState private var focused: Bool
    /// Whether one of the preview's buttons has the keyboard, rather than the preview itself.
    @FocusState private var onButton: Bool

    var body: some View {
        if let machine = library.machines.first(where: { $0.id == preview.machine }) {
            look(at: machine)
        } else {
            // It was removed while being looked at.
            Color.clear.onAppear { library.closePreview() }
        }
    }

    private func look(at machine: Machine) -> some View {
        let running = library.running.contains(machine.id)
        let paused = library.statuses[machine.id]?.paused == true
        // Of one that is off, the picture that is kept, which is the one the date is of.
        let fresh = running ? live?.picture(of: machine.id) : nil
        let picture = posed.map(\.picture) ?? fresh ?? library.pictures[machine.id]
        let others = running ? live?.others(of: machine.id) ?? [] : []
        let seen = posed.map(\.seen) ?? library.pictureDate(of: machine.id)
        let state = library.stateWords(of: machine)
        let when = running ? state : seen.map {
            String(localized: "Last seen \($0.formatted(date: .abbreviated, time: .shortened))")
        }
        return VStack(spacing: 12) {
            HStack(spacing: 10) {
                Image(systemName: machine.symbolName)
                    .foregroundStyle(machine.accentColour?.colour ?? Color.secondary)
                    .accessibilityHidden(true)
                Text(machine.name).font(.title3.weight(.semibold)).lineLimit(1)
                Text(state).foregroundStyle(.secondary)
                Spacer()
                if preview.order.count > 1 {
                    button("Previous machine", "chevron.left") { library.movePreview(-1) }
                    button("Next machine", "chevron.right") { library.movePreview(1) }
                }
                Button("Open") {
                    library.closePreview()
                    library.page = .machine(machine.id)
                }
                .help("Go to the machine’s page")
                // Return opens, so that nothing here needs Tab. Not under the palette, whose Return is its own.
                .keyboardShortcut(library.showingPalette ? nil : .defaultAction)
                button("Close", "xmark") { library.closePreview() }
                    .keyboardShortcut(.cancelAction)
            }
            HStack(spacing: 8) {
                screen(picture, of: machine, when: when)
                ForEach(others.indices, id: \.self) { screen(others[$0], of: machine, monitor: $0 + 1, when: when) }
            }
            if !running {
                Text(when ?? String(localized: "No picture yet. One is taken while the machine runs."))
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        // True when anything inside has the focus.
        .focused($onButton)
        .padding(16)
        // Round with the screen inside: its 12 and the 16 of padding.
        .floatingGlass(.rect(cornerRadius: Corner.float), tint: Color(nsColor: .windowBackgroundColor).opacity(0.55))
        .shadow(color: .black.opacity(0.25), radius: 30, y: 16)
        // Outside the panel, which is only as large as what it holds: the space round the screen is then even.
        .frame(maxWidth: 920, maxHeight: 680)
        .focusSection()
        .padding(32)
        .focusable()
        .focusEffectDisabled()
        .focused($focused)
        .onAppear { focused = true }
        // The palette, opened over this, took the keyboard: without it the arrows and Space here do nothing.
        .onChange(of: library.showingPalette) { _, showing in
            if !showing { DispatchQueue.main.async { focused = true } }
        }
        // Space is left to a button inside that has the keyboard.
        .onKeyPress(.space) { onButton ? .ignored : close() }
        .onKeyPress(.escape) { close() }
        // Tab would go to what is behind.
        .onKeyPress(keys: [.tab, KeyEquivalent("\u{19}")]) { _ in .handled }
        .onKeyPress(.leftArrow) { move(-1) }
        .onKeyPress(.upArrow) { move(-1) }
        .onKeyPress(.rightArrow) { move(1) }
        .onKeyPress(.downArrow) { move(1) }
        .onExitCommand { library.closePreview() }
        .accessibilityAddTraits(.isModal)
        // Started over for another machine, and when it starts, stops or pauses.
        .task(id: "\(machine.id) \(running) \(paused)") { await watch(machine, running: running, paused: paused) }
        // In the middle of the window. Last, so that what takes the keyboard is the panel alone.
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func screen(_ picture: NSImage?, of machine: Machine, monitor: Int = 0, when: String?) -> some View {
        ZStack {
            Color.black
            if let picture {
                Image(nsImage: picture).resizable().aspectRatio(contentMode: .fit)
            } else {
                Image(systemName: machine.symbolName)
                    .font(.system(size: 56))
                    .foregroundStyle(.white.opacity(0.35))
            }
        }
        // A monitor the guest has given another shape keeps it.
        .aspectRatio(picture.flatMap { $0.size.height > 0 ? $0.size.width / $0.size.height : nil }
            ?? CGFloat(machine.width) / CGFloat(machine.height), contentMode: .fit)
        .clipShape(.rect(cornerRadius: Corner.panel))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(picture == nil ? Text("No picture of \(machine.name)")
            : monitor == 0 ? Text("Screen of \(machine.name)") : Text("Screen \(monitor + 1) of \(machine.name)"))
        .accessibilityValue(when ?? "")
        .accessibilityAddTraits(.isImage)
    }

    private func button(_ title: LocalizedStringKey, _ symbol: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: symbol).labelStyle(.iconOnly).frame(width: 16, height: 16)
        }
        .buttonStyle(.bordered)
        .buttonBorderShape(.circle)
        .help(title)
    }

    private func close() -> KeyPress.Result {
        library.closePreview()
        return .handled
    }

    private func move(_ step: Int) -> KeyPress.Result {
        library.movePreview(step)
        return .handled
    }

    /// Take the screen of a running machine once a second, at its full size, into a file of the preview's own. Once is
    /// enough of one that is paused.
    private func watch(_ machine: Machine, running: Bool, paused: Bool) async {
        guard running, posed == nil, !library.stillLife else { return }
        let file = FileManager.default.temporaryDirectory
            .appendingPathComponent("notvm-look-\(machine.id.uuidString).png")
        defer { try? FileManager.default.removeItem(at: file) }
        // A screen on which nothing moved is not decoded and drawn again.
        var last: [Data]?
        while !Task.isCancelled {
            if let taken = await library.look(at: machine, into: file), !Task.isCancelled {
                if taken != last, let frame = LiveFrame(machine: machine.id, files: taken) {
                    last = taken
                    live = frame
                }
                if paused, last != nil { return }
            }
            try? await Task.sleep(for: .seconds(CorePressure.isUnderPressure(thermal: ProcessInfo.processInfo.thermalState,
                                                                  lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled) ? 4 : 1))
        }
    }
}
