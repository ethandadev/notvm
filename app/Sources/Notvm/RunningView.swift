import SwiftUI

/// The picture of a machine's screen. While it runs, clicking it goes to the machine's window.
struct ScreenPreview: View {
    @Environment(Library.self) private var library
    let machine: Machine
    /// What to say on the picture of a machine that is not running, as a label and not only a dimmer picture.
    var badge: MachineState?
    /// What a click does while the machine is off. Without it, the picture is only a picture then.
    var open: (() -> Void)?
    /// Whether a picture-less screen says the machine's name. Off where the name is written right beside it.
    var named = true
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var running: Bool { library.running.contains(machine.id) }
    private var paused: Bool { library.statuses[machine.id]?.paused == true }
    private var suspending: Bool { library.suspending.contains(machine.id) }
    private var clickable: Bool { running || open != nil }

    var body: some View {
        Button {
            if running { library.showWindow(of: machine.id) } else { open?() }
        } label: {
            screen
        }
        .buttonStyle(PressStyle())
        .allowsHitTesting(clickable)
        .help(running ? "Show the machine’s window" : open != nil ? "Open \(machine.name)" : "The screen as it was last seen")
        .accessibilityLabel(running ? "Show the window of \(machine.name)"
            : open != nil ? "Open \(machine.name)" : "Last screen of \(machine.name)")
        // Not a button to VoiceOver either when a click would do nothing.
        .accessibilityRemoveTraits(clickable ? [] : .isButton)
        .accessibilityAddTraits(clickable ? [] : .isImage)
        .onAppear { library.watch(true) }
        .onDisappear { library.watch(false) }
    }

    private var screen: some View {
        ZStack {
            if library.pictures[machine.id] == nil {
                // No picture yet: the machine's own colour, dimly, rather than a black box.
                let tint = machine.accentColour?.colour ?? Color.gray
                LinearGradient(colors: [tint.opacity(0.45), tint.opacity(0.12)], startPoint: .topLeading,
                               endPoint: .bottomTrailing)
                    .background(Color(white: 0.1))
            } else {
                Color.black
            }
            if let picture = library.pictures[machine.id] {
                Image(nsImage: picture)
                    .resizable()
                    .aspectRatio(contentMode: .fit)
                    .opacity(running && !paused ? 1 : 0.45)
                .transition(.opacity)
            } else if named {
                // At the top, clear of the start button in the middle and the state badge at the bottom.
                HStack(spacing: 6) {
                    Image(systemName: machine.symbolName).font(.title3)
                    Text(machine.name).font(.callout.weight(.medium)).lineLimit(1)
                }
                .foregroundStyle(.white.opacity(0.7))
                .padding(12)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .accessibilityHidden(true)
            }
            if paused || suspending {
                // Smaller on the header's little picture, which the card's size would all but cover.
                Label(suspending ? "Suspending…" : "Paused", systemImage: suspending ? "moon.zzz.fill" : "pause.fill")
                    .font(badge == nil ? .subheadline.weight(.medium) : .headline)
                    .padding(.horizontal, badge == nil ? 10 : 14)
                    .padding(.vertical, badge == nil ? 5 : 8)
                    .glassEffect()
            } else if let badge, !running, badge != .running, badge != .paused {
                Label(badge.title, systemImage: badge == .suspended ? "moon.zzz.fill" : "power")
                    .font(.subheadline.weight(.medium))
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .glassEffect()
                    .padding(8)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
            }
        }
        .aspectRatio(CGFloat(machine.width) / CGFloat(machine.height), contentMode: .fit)
        .clipShape(.rect(cornerRadius: Corner.panel))
        // Only light and colour change here, but a spring is for what moves.
        .animation(reduceMotion ? .fade : .flow, value: paused)
        .animation(.settle, value: running)
    }
}

/// Processor, memory and time up, in one line.
struct UsageLine: View {
    @Environment(Library.self) private var library
    let machine: Machine
    /// Whether a small line of the last half minute goes at the end.
    var sparkline = false

    var body: some View {
        if let usage = library.usage[machine.id] {
            let percent = Int((usage.cores * 100 / Double(max(1, machine.cpus))).rounded())
            let memory = DiskSpace.capacity(Int64(usage.memory))
            let since = library.since[machine.id]
            let words = words(percent: percent, memory: memory, since: since)
            // Where there is not room for all of it, the time goes first and then the graph: nothing wraps.
            ViewThatFits(in: .horizontal) {
                line(percent: percent, memory: memory, since: since, graph: sparkline)
                line(percent: percent, memory: memory, since: nil, graph: sparkline)
                line(percent: percent, memory: memory, since: nil, graph: false)
            }
            .font(.callout.monospacedDigit())
            .foregroundStyle(.secondary)
            // What the short line leaves out is still here.
            .help(words)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(words)
            .accessibilityAddTraits(.isStaticText)
        }
    }

    private func line(percent: Int, memory: String, since: Date?, graph: Bool) -> some View {
        HStack(spacing: 12) {
            // Each has the room of its widest, so that which line fits does not change with this second's figures.
            figure("cpu", widest: Text(1.0, format: .percent.precision(.fractionLength(0)))) {
                Text(Double(percent) / 100, format: .percent.precision(.fractionLength(0)))
            }
            figure("memorychip", widest: Text(DiskSpace.capacity(100_620_000_000))) { Text(memory) }
            if let since {
                figure("clock") { Text(since, style: .timer) }
            }
            Spacer(minLength: 0)
            if graph { UsageSparkline(machine: machine) }
        }
        .lineLimit(1)
    }

    /// A symbol and its number, closer than a `Label` sets them, and never cut: that is how the line's width is known.
    private func figure(_ symbol: String, widest: Text? = nil, _ text: () -> Text) -> some View {
        HStack(spacing: 4) {
            Image(systemName: symbol)
            ZStack(alignment: .leading) {
                widest?.hidden()
                text()
            }
        }
        .fixedSize()
    }

    private func words(percent: Int, memory: String, since: Date?) -> String {
        // Under a minute there is nothing to say of the time, which would read as "0 minutes".
        guard let since, Date.now.timeIntervalSince(since) >= 60 else {
            return String(localized: "Processor \(percent)% of \(machine.cpus) cores, memory \(memory)")
        }
        let time = Duration.seconds(max(0, Date.now.timeIntervalSince(since)))
            .formatted(.units(allowed: [.days, .hours, .minutes], width: .wide))
        return String(localized: "Processor \(percent)% of \(machine.cpus) cores, memory \(memory), running for \(time)")
    }
}

/// Every machine at a glance.
struct OverviewView: View {
    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage("overviewSort") private var sort = OverviewSort.library
    @AppStorage("overviewGroupByState") private var grouped = false
    /// Whether the cards have come in once since the app opened. After that they are there at once, and take a click.
    private static var arrived = false
    @State private var entrance = !OverviewView.arrived
    /// What is typed in the sidebar's search field: the overview has none of its own.
    private var query: String { library.machineQuery }

    private var filtering: Bool { !LibraryFilter.words(query).isEmpty }

    private func state(of machine: Machine) -> MachineState {
        MachineState(running: library.running.contains(machine.id), paused: library.statuses[machine.id]?.paused == true,
                     suspended: library.isSuspended(machine), template: machine.template == true)
    }

    var body: some View {
        ZStack {
            if !library.machines.isEmpty {
                grid.transition(.opacity)
            } else {
                // Where the first machine will be, and until there is one on its way, how to get one.
                ZStack {
                    ScrollView { DownloadCards() }
                    if library.downloads.cards.isEmpty {
                        NoMachines().transition(.opacity)
                    }
                }
                .animation(.fade, value: library.downloads.cards.isEmpty)
                .transition(.opacity)
            }
        }
        // One gives way to another by fading only.
        .animation(.fade, value: library.machines.isEmpty)
        .navigationTitle("All Machines")
        .toolbar {
            if !library.machines.isEmpty {
                ToolbarItem {
                    Menu("Sort and group", systemImage: "arrow.up.arrow.down") {
                        Picker("Sort by", selection: $sort) {
                            ForEach(OverviewSort.allCases) { Text($0.title).tag($0) }
                        }
                        .pickerStyle(.inline)
                        Divider()
                        Toggle("Group by state", isOn: $grouped)
                    }
                    .help("Change the order of the machines here")
                    .disabled(library.showingPalette || library.previewing != nil)
                    .accessibilityHidden(true, isEnabled: library.showingPalette || library.previewing != nil)
                }
            }
        }
    }

    private var grid: some View {
        let found = OverviewOrder.filter(library.machines, query: query, state: state(of:))
        let groups = OverviewOrder.arrange(found, by: sort, grouped: grouped, state: state(of:))
        return ScrollView {
            // With no spacing of its own: without downloads there is to be nothing above the cards.
            VStack(spacing: 0) {
                DownloadCards(margin: [.horizontal, .top])
                if found.isEmpty {
                    ContentUnavailableView.search(text: query.trimmingCharacters(in: .whitespacesAndNewlines))
                        .padding(.top, 60)
                } else {
                    VStack(alignment: .leading, spacing: Space.page) {
                        ForEach(groups) { group in
                            if let state = group.state {
                                HStack {
                                    Text(state.title)
                                    Spacer()
                                    Text("\(group.machines.count)").monospacedDigit()
                                }
                                .font(.headline)
                                .foregroundStyle(.secondary)
                                .accessibilityElement(children: .combine)
                                .accessibilityAddTraits(.isHeader)
                            }
                            // Wide enough that the one column of the smallest window fills it, as the downloads do.
                            // Level at the top, where only some cards of a row have tags.
                            LazyVGrid(columns: [GridItem(.adaptive(minimum: 260, maximum: 520), spacing: Space.page,
                                                         alignment: .top)],
                                      spacing: Space.page) {
                                ForEach(Array(group.machines.enumerated()), id: \.element.id) { order, machine in
                                    OverviewCard(machine: machine, state: state(of: machine),
                                                 order: groups.flatMap { $0.machines.map(\.id) })
                                        .tilts(by: 5, lift: 1.015, corner: Corner.card, casts: false)
                                        .arrives(order, enabled: entrance)
                                        // One that is made or removed later grows in or shrinks away where it is.
                                        .transition(.moving(.scale(scale: 0.96).combined(with: .opacity),
                                                            still: reduceMotion))
                                }
                            }
                        }
                    }
                    .padding(Space.page)
                }
            }
            // The cards below make way for a download, and close up after it.
            .animation(.moves(still: reduceMotion), value: library.downloads.cards.map(\.id))
        }
        .animation(.moves(still: reduceMotion), value: groups.map { $0.machines.map(\.id) })
        .onAppear { Self.arrived = true }
        // What is added once they are all in has its own way in.
        .task {
            try? await Task.sleep(for: .seconds(1))
            entrance = false
        }
        // The focus stays in the field, so VoiceOver is told what the search left.
        .onChange(of: found.count) { _, count in
            guard filtering else { return }
            AccessibilityNotification.Announcement(String(localized: "Showing \(count) of \(library.machines.count)")).post()
        }
    }
}

/// One machine of the overview: its screen, what it is doing, and what can be done to it.
private struct OverviewCard: View {
    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let machine: Machine
    let state: MachineState
    /// The cards as they are laid out, for the preview's arrows.
    let order: [UUID]
    /// What the machine's disk takes on the Mac and how large it is, once known.
    @State private var space: DiskSpace?
    /// Whether one of the card's buttons has the keyboard, rather than the card itself.
    @FocusState private var onButton: Bool

    private var running: Bool { library.running.contains(machine.id) }
    private var template: Bool { machine.template == true }
    private var suspended: Bool { library.isSuspended(machine) }
    private var suspending: Bool { library.suspending.contains(machine.id) }
    private var busy: Bool { library.busy.contains(machine.id) }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ScreenPreview(machine: machine, badge: state) { library.page = .machine(machine.id) }
                .aspectRatio(16 / 10, contentMode: .fit)
            HStack {
                if machine.accentColour != nil || machine.glyph != nil {
                    Image(systemName: machine.symbolName)
                        .foregroundStyle(machine.accentColour?.colour ?? Color.secondary)
                        .accessibilityHidden(true)
                }
                Button(machine.name) { library.page = .machine(machine.id) }
                    .buttonStyle(.plain)
                    .font(.headline)
                    .lineLimit(1)
                    // So that VoiceOver can go from card to card by heading.
                    .accessibilityAddTraits(.isHeader)
                if machine.pinned == true {
                    Image(systemName: "pin.fill")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .help("Pinned")
                        .accessibilityLabel("Pinned")
                }
                Spacer()
                // A circle, as a single symbol is everywhere. A plain fill: the card scrolls and tilts, and glass would cost.
                action
                    .controlSize(.large)
                    .buttonBorderShape(.circle)
            }
            CardLine(machine: machine, summary: summary, running: running)
            // As high as the line with its graph, so that the grid does not jump as a machine starts or stops.
            .frame(height: 18, alignment: .leading)
            if let footnote {
                // The sizes alone could be taken for memory when read out.
                let spoken = space == nil ? footnote : String(localized: "\(footnote) on disk")
                Text(footnote)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .help(spoken)
                    .accessibilityLabel(spoken)
            }
            if let tags = machine.tags, !tags.isEmpty {
                TagChips(tags: tags)
            }
        }
        // True when anything inside has the focus.
        .focused($onButton)
        // What a machine starting or stopping changes here moves there.
        .animation(.moves(still: reduceMotion), value: state)
        .padding(12)
        // Content, not something that floats over it: a fill and a hairline, not glass.
        .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: Corner.card))
        .overlay { RoundedRectangle(cornerRadius: Corner.card).strokeBorder(.separator).allowsHitTesting(false) }
        .contrastEdge(.rect(cornerRadius: Corner.card))
        // One card to move through, named for the machine and what it is doing, with its buttons inside.
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(machine.name), \(state.said(suspending: suspending))")
        // Reached by the keyboard as one thing: Return opens its page, Space looks at its screen.
        .focusable()
        .contentShape(.focusEffect, .rect(cornerRadius: Corner.card))
        // Left to a button inside that has the keyboard.
        .onKeyPress(.return) {
            guard !onButton else { return .ignored }
            library.page = .machine(machine.id)
            return .handled
        }
        .onKeyPress(.space) {
            guard !onButton else { return .ignored }
            library.preview(machine.id, among: order)
            return .handled
        }
        .accessibilityAction(named: "Quick Look") { library.preview(machine.id, among: order) }
        .contextMenu { MachineMenu(machine: machine) }
        .task(id: machine.disk) { space = DiskSpace(machine.disk) }
        // A machine that starts or stops has written to its disk.
        .onChange(of: running) { space = DiskSpace(machine.disk) }
    }

    /// One button whose symbol and name follow the state, so that one symbol turns into the next.
    private var action: some View {
        let (title, symbol, help): (String, String, LocalizedStringKey) = if running {
            (String(localized: "Shut down \(machine.name)"), "power", "Shut down")
        } else if template {
            (String(localized: "New machine from \(machine.name)"), "plus.square.on.square", "New Machine from Template")
        } else if suspended {
            (String(localized: "Resume \(machine.name)"), "play.fill", "Resume")
        } else {
            (String(localized: "Start \(machine.name)"), "play.fill", "Start")
        }
        return Button {
            if running {
                // Start was in this place a moment ago: the second click of a double-click on it is not for Shut Down.
                let since = library.since[machine.id] ?? .distantPast
                guard Date.now.timeIntervalSince(since) > NSEvent.doubleClickInterval else { return }
                library.shutDown(machine.id)
            } else if template {
                Task { await library.duplicateAnnounced(machine) }
            } else {
                library.start(machine)
            }
        } label: {
            Label {
                Text(title)
            } icon: {
                // All in one size of box, so that the circles are equal whatever the symbol.
                Image(systemName: symbol).frame(width: 16, height: 16)
            }
        }
        .labelStyle(.iconOnly)
        .contentTransition(.symbolEffect(.replace))
        .help(help)
        .disabled(running ? suspending : busy)
    }

    /// What a machine is, and what state it is in when that is not plain from its buttons.
    private var summary: Text {
        let (system, cpus, memory) = (machine.system.rawValue, machine.cpus, machine.memoryGB)
        // A macOS machine says nothing of its use, so it is only said to be running.
        if running { return Text("Running · \(system) · \(cpus) cores · \(memory) GB") }
        if template { return Text("Template · \(system) · \(cpus) cores · \(memory) GB") }
        if suspended { return Text("Suspended · \(system) · \(cpus) cores · \(memory) GB") }
        return Text("\(system) · \(cpus) cores · \(memory) GB")
    }

    /// When the machine was last used, and what its disk takes.
    private var footnote: String? {
        let taken = space?.ofSize
        let last = machine.lastStarted.flatMap { date -> String? in
            guard !running else { return nil }
            return String(localized: "Last used \(date.formatted(.relative(presentation: .named)))")
        }
        switch (last, taken) {
        case let (last?, taken?): return String(localized: "\(last) · \(taken)")
        case let (last?, nil): return last
        case let (nil, taken?): return taken
        default: return nil
        }
    }
}

extension DiskSpace {
    /// What the disk takes of its size, "12 GB of 64 GB".
    var ofSize: String { String(localized: "\(Self.capacity(used)) of \(Self.capacity(size))") }
}

/// What is under a card's name: the figures of a machine at work, or else what it is. A view of its own, because what
/// it reads changes every second, and the card with its picture must not be built again for that.
private struct CardLine: View {
    @Environment(Library.self) private var library
    let machine: Machine
    let summary: Text
    let running: Bool

    var body: some View {
        if running, library.usage[machine.id] != nil {
            UsageLine(machine: machine, sparkline: true)
        } else {
            summary
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
    }
}

/// A machine's tags, as small chips.
private struct TagChips: View {
    let tags: [String]
    private let most = 3

    var body: some View {
        HStack(spacing: 4) {
            ForEach(tags.prefix(most), id: \.self) { chip(Text($0)) }
            if tags.count > most { chip(Text("+\(tags.count - most)")) }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Tags: \(tags.joined(separator: ", "))")
    }

    private func chip(_ text: Text) -> some View {
        text
            .font(.caption2)
            .lineLimit(1)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(.quaternary, in: .capsule)
            .contrastEdge(Capsule(style: .circular))
    }
}

/// The machines, from the menu bar.
struct MenuBarMenu: View {
    @Environment(Library.self) private var library
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings

    /// The machines, the pinned ones first.
    private var ordered: [Machine] { library.pinnedMachines + library.unpinnedMachines }

    var body: some View {
        let count = library.running.count
        ShutdownLaterWarnings(library: library)
        if count > 0 {
            // A menu has no badge to put on the icon, so the count is the first line.
            Text("\(count) running")
            Divider()
        }
        if library.pinnedMachines.isEmpty {
            ForEach(ordered, content: row)
        } else {
            Section("Pinned") {
                ForEach(library.pinnedMachines, content: row)
                StartPinnedButton(library: library)
            }
            Section("Machines") { ForEach(library.unpinnedMachines, content: row) }
        }
        if count > 1 {
            Divider()
            Button("Suspend All") { Task { await library.suspendAll() } }
                .disabled(library.suspendingAllAt != nil)
            if library.canPauseAll { PauseAllButton(library: library) }
            Button("Shut Down All") { library.shutDownAll() }
        }
        Divider()
        Button("New Machine…") {
            showMainWindow()
            library.creating = true
        }
        Button("Open notvm") { showMainWindow() }
        // Not a SettingsLink, which leaves the app behind whatever else is in front.
        Button("Settings…") {
            openSettings()
            NSApp.activate()
        }
        Divider()
        Button("Quit notvm") { NSApp.terminate(nil) }
    }

    private func row(_ machine: Machine) -> some View {
        let running = library.running.contains(machine.id)
        let paused = library.statuses[machine.id]?.paused == true
        let suspended = library.isSuspended(machine)
        let suspending = library.suspending.contains(machine.id)
        let busy = library.busy.contains(machine.id)
        // The words the rest of the app uses. Nothing is said of one that is off.
        let state: String? = running || suspended
            ? MachineState(running: running, paused: paused, suspended: suspended, template: false).said(suspending: suspending) : nil
        return Menu {
            if running {
                usage(of: machine)
                Button("Show Window") { library.showWindow(of: machine.id) }
                if machine.hasControls {
                    Button("Enter Immersive Mode") { library.enterImmersive(machine.id) }.disabled(paused)
                    Button(paused ? "Resume" : "Pause") { library.togglePause(machine.id) }.disabled(suspending)
                    Button("Suspend") { library.suspend(machine.id) }
                        .disabled(machine.disposable == true || suspending)
                    Button("Save Screenshot…") { library.saveScreenshot(of: machine.id) }.disabled(paused)
                }
                if machine.sshCommand() != nil {
                    Button("Copy ssh Command") { library.copySSHCommand(of: machine) }
                    Button("Open ssh in Terminal") { library.openSSH(of: machine) }
                }
                if library.offersRestart(machine) {
                    Button("Restart…") {
                        library.restartAsked = Restart.Request(machine: machine.id)
                        showMainWindow()
                    }
                    .disabled(!library.canRestart(machine))
                }
                Button("Shut Down") { library.shutDown(machine.id) }.disabled(suspending)
                // Left out rather than dimmed: a menu inside a menu does not dim.
                if !suspending { ShutdownLaterMenu(library: library, machine: machine) }
                // The question is asked in the window of the app, as it is from the sidebar.
                Button("Force Stop…") {
                    library.stopping = machine.id
                    showMainWindow()
                }
            } else if machine.template == true {
                Button("New Machine from Template") {
                    Task {
                        guard await library.duplicateAnnounced(machine) != nil else { return }
                        showMainWindow()
                    }
                }
                .disabled(busy)
            } else {
                Button(suspended ? "Resume" : "Start") { library.start(machine) }
                    .disabled(busy)
                if machine.hasControls {
                    Divider()
                    Button("Take Snapshot") {
                        Task { await library.takeSnapshotAnnounced(of: machine, fromMenuBar: true) }
                    }
                        .disabled(busy)
                    Button("Restore Last Snapshot…") { Task { await library.restoreLastSnapshot(of: machine) } }
                        .disabled(busy)
                }
            }
            Divider()
            Button(machine.pinned == true ? "Unpin" : "Pin") { library.togglePinned(machine.id) }
        } label: {
            let title = state.map { "\(machine.name) — \($0)" } ?? machine.name
            // A machine that was given a look shows it here, where a menu draws an image as it is given.
            if machine.accentColour != nil || machine.glyph != nil,
               let image = MachineLook.menuImage(symbol: machine.symbolName, accent: machine.accentColour) {
                Label { Text(title) } icon: { Image(nsImage: image) }
            } else {
                Text(title)
            }
        }
    }

    /// What a running machine uses, and a small line of how that went, as the first line of its menu.
    @ViewBuilder private func usage(of machine: Machine) -> some View {
        if let now = library.usage[machine.id] {
            let shares = SparklineData.shares(of: library.history[machine.id] ?? [], cpus: machine.cpus,
                                              memoryBytes: UInt64(machine.memoryGB) * 1_073_741_824)
            let percent = Int((now.cores * 100 / Double(max(1, machine.cpus))).rounded())
            let text = String(localized: "\(percent)% of \(machine.cpus) cores · \(DiskSpace.capacity(Int64(now.memory)))")
            if let image = SparklineData.menuImage(cpu: shares.cpu, memory: shares.memory) {
                Label { Text(text) } icon: { Image(nsImage: image) }
            } else {
                Text(text)
            }
            Divider()
        }
    }

    private func showMainWindow() {
        openWindow(id: "main")
        NSApp.activate()
    }
}
