import SwiftUI

/// Finding a command by typing a little of it.
enum PaletteSearch {
    /// The places in `titles` of those the query finds, best first and otherwise in their own order. Every word of the
    /// query has to be in a title; or the query is the first letters of the title's words. `tags` are those of the
    /// machine each title is about, which find it too, after what its title finds.
    static func matches(_ query: String, in titles: [String], tags: [[String]] = []) -> [Int] {
        let wanted = words(query)
        guard !wanted.isEmpty else { return Array(titles.indices) }
        let joined = wanted.joined()
        let ranked: [(rank: Int, place: Int)] = titles.enumerated().compactMap { place, title in
            let have = words(title)
            let whole = have.joined()
            if whole.hasPrefix(joined) { return (0, place) }
            if wanted.allSatisfy({ word in have.contains { $0.hasPrefix(word) } }) { return (1, place) }
            if wanted.allSatisfy({ whole.contains($0) }) { return (2, place) }
            if have.compactMap(\.first).map(String.init).joined().hasPrefix(joined) { return (3, place) }
            let tagged = tags.indices.contains(place) ? tags[place].map { words($0).joined() } : []
            if !tagged.isEmpty, wanted.allSatisfy({ word in ([whole] + tagged).contains { $0.contains(word) } }) {
                return (4, place)
            }
            return nil
        }
        return ranked.sorted { ($0.rank, $0.place) < ($1.rank, $1.place) }.map(\.place)
    }

    /// "1 result", "3 results": an attributed string, because the inflection is markdown that a plain String keeps as typed.
    static func resultCount(_ count: Int) -> AttributedString {
        AttributedString(localized: "^[\(count) result](inflect: true)")
    }

    /// Words as they are compared: lower case, without accents, and with "Wi-Fi" as one.
    private static func words(_ text: String) -> [String] {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: .current)
            .replacingOccurrences(of: "-", with: "")
            .split { !$0.isLetter && !$0.isNumber }
            .map(String.init)
    }
}

/// One thing the palette can do.
private struct Command: Identifiable {
    let id: String
    let title: String
    let symbol: String
    /// The shortcut of the same thing in the menus, said for the machine they act on.
    var shortcut: String?
    /// The tags of the machine it is about.
    var tags: [String] = []
    let run: @MainActor () -> Void
}

/// Everything the app can do, a few keystrokes away: ⌘K, type, Return.
struct CommandPalette: View {
    @Environment(Library.self) private var library
    @Environment(Connections.self) private var connections: Connections?
    @Environment(\.openSettings) private var openSettings
    @Environment(\.accessibilityReduceMotion) private var still
    @State private var query = ""
    @State private var chosen = 0
    @FocusState private var typing: Bool
    /// Where the pointer was when the palette opened. A row that appears under a pointer at rest is not chosen.
    @State private var rested = NSEvent.mouseLocation

    var body: some View {
        let all = commands
        let shown = PaletteSearch.matches(query, in: all.map(\.title), tags: all.map(\.tags)).map { all[$0] }
        // What Return would do now.
        let current = shown.indices.contains(chosen) ? shown[chosen].title : nil
        ZStack(alignment: .top) {
            // Over the toolbar too, so that the whole window steps back.
            Color.black.opacity(0.12)
                .contentShape(.rect)
                .onTapGesture { close() }
                .accessibilityHidden(true)
                .ignoresSafeArea()
            VStack(spacing: 0) {
                HStack(spacing: 10) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
                    TextField("Search actions and machines", text: $query)
                        .textFieldStyle(.plain)
                        .focused($typing)
                        .accessibilityHint(current.map { Text("Return chooses “\($0)”.") } ?? Text("No matches"))
                        .onSubmit { run(shown) }
                        .onKeyPress(.downArrow) { move(1, among: shown.count) }
                        .onKeyPress(.upArrow) { move(-1, among: shown.count) }
                        .onKeyPress(.escape) {
                            close()
                            return .handled
                        }
                        .accessibilityValue(Text(PaletteSearch.resultCount(shown.count)))
                    if !query.isEmpty {
                        Text(PaletteSearch.resultCount(shown.count))
                            .font(.callout.monospacedDigit())
                            .foregroundStyle(.secondary)
                            .accessibilityHidden(true)
                    }
                }
                .font(.title3)
                .padding(16)
                Divider()
                if shown.isEmpty {
                    Text("No action or machine matches that. Try fewer or different words.")
                        .foregroundStyle(.secondary)
                        .padding(24)
                } else {
                    list(shown)
                }
            }
            .frame(width: 520)
            // Glass enough to sit over the window, and opaque enough to be read over anything in it.
            .background(Color(nsColor: .windowBackgroundColor).opacity(0.82), in: .rect(cornerRadius: 20))
            .glassEffect(.regular, in: .rect(cornerRadius: 20))
            .shadow(color: .black.opacity(0.22), radius: 30, y: 16)
            .padding(.top, 70)
        }
        .onAppear {
            typing = true
            if case .palette(let words) = library.asked { query = words }
        }
        .onChange(of: query) { chosen = 0 }
        // The focus stays in the field while the arrows move the choice, so VoiceOver is told what is chosen.
        .onChange(of: current) { _, title in
            AccessibilityNotification.Announcement(title ?? String(localized: "No matches")).post()
        }
        .onExitCommand { close() }
        .accessibilityAddTraits(.isModal)
    }

    private func list(_ shown: [Command]) -> some View {
        ScrollViewReader { scroll in
            ScrollView {
                VStack(spacing: 2) {
                    ForEach(Array(shown.enumerated()), id: \.element.id) { place, command in
                        Button {
                            chosen = place
                            run(shown)
                        } label: {
                            HStack(spacing: 12) {
                                Image(systemName: command.symbol).frame(width: 22).accessibilityHidden(true)
                                Text(command.title).lineLimit(1)
                                Spacer()
                                if let shortcut = command.shortcut {
                                    Text(shortcut)
                                        .font(.callout.monospaced())
                                        .foregroundStyle(.secondary)
                                        .accessibilityHidden(true)
                                }
                                if place == chosen {
                                    Image(systemName: "return").foregroundStyle(.secondary).accessibilityHidden(true)
                                }
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .contentShape(.rect)
                            .background(place == chosen ? Color.accentColor.opacity(0.30) : .clear,
                                        in: .rect(cornerRadius: 10))
                            .overlay {
                                if place == chosen {
                                    RoundedRectangle(cornerRadius: 10).strokeBorder(Color.accentColor.opacity(0.55), lineWidth: 1)
                                }
                            }
                        }
                        .buttonStyle(.plain)
                        .onContinuousHover { _ in
                            if NSEvent.mouseLocation != rested { chosen = place }
                        }
                        .accessibilityAddTraits(place == chosen ? .isSelected : [])
                        .accessibilityHint(command.shortcut.map { Text("Shortcut \($0)") } ?? Text(""))
                        .id(command.id)
                    }
                }
                .padding(8)
                // Room to scroll the last row clear of the fade.
                .padding(.bottom, 14)
            }
            // The list fades out at its bottom edge rather than being cut off.
            .mask(alignment: .bottom) {
                VStack(spacing: 0) {
                    Rectangle()
                    LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom).frame(height: 14)
                }
            }
            // As tall as what it lists, up to nine rows or so.
            .frame(height: min(CGFloat(shown.count) * 36 + 30, 340))
            .onChange(of: chosen) { _, place in
                if shown.indices.contains(place) { scroll.scrollTo(shown[place].id) }
            }
        }
    }

    private func move(_ step: Int, among count: Int) -> KeyPress.Result {
        if count > 0 { chosen = (chosen + step + count) % count }
        return .handled
    }

    private func run(_ shown: [Command]) {
        guard shown.indices.contains(chosen) else { return }
        let command = shown[chosen]
        close()
        command.run()
    }

    private func close() {
        withAnimation(still ? nil : .flow) { library.showingPalette = false }
    }

    /// What can be done now: to the selected machine first, then to the machines last used, then to the app.
    private var commands: [Command] {
        var commands: [Command] = []
        let selected = library.selected
        let machines = RecentMachines.order(library.machines, selected: selected?.id)
        for machine in machines {
            let id = machine.id
            // The menus' shortcuts are for the machine that is selected.
            let chosen = id == selected?.id
            func add(_ verb: String, _ title: String, _ symbol: String, shortcut: String? = nil,
                     _ run: @escaping @MainActor () -> Void) {
                commands.append(Command(id: "\(verb) \(id)", title: title, symbol: symbol,
                                        shortcut: chosen ? shortcut : nil, tags: machine.tags ?? [], run: run))
            }
            let name = machine.name
            if library.running.contains(id) {
                let paused = library.statuses[id]?.paused == true
                add("window", String(localized: "Show \(name)’s Window"), "macwindow", shortcut: "⇧⌘W") {
                    library.showWindow(of: id)
                }
                if machine.hasControls {
                    add("pause", paused ? String(localized: "Resume \(name)") : String(localized: "Pause \(name)"),
                        paused ? "play.fill" : "pause.fill", shortcut: "⌘P") { library.togglePause(id) }
                    if machine.disposable != true {
                        add("suspend", String(localized: "Suspend \(name)"), "moon.zzz", shortcut: "⌥⌘S") {
                            library.suspend(id)
                        }
                    }
                }
                if library.canEjectSticks(id) {
                    add("eject", String(localized: "Eject USB Sticks of \(name)"), "eject") {
                        Task { await library.ejectSticks(id) }
                    }
                }
                add("shutdown", String(localized: "Shut Down \(name)"), "power", shortcut: "⌘.") { library.shutDown(id) }
                add("stop", String(localized: "Force Stop \(name)…"), "xmark.octagon") { library.stopping = id }
                if machine.hasControls {
                    if !paused {
                        add("immersive", String(localized: "Enter Immersive Mode for \(name)"),
                            "arrow.up.left.and.arrow.down.right") { library.enterImmersive(id) }
                    }
                    if !paused {
                        add("send", String(localized: "Send Files to \(name)…"), "arrow.down.doc") {
                            library.chooseFilesToSend(to: id)
                        }
                    }
                    add("screenshot", String(localized: "Copy Screenshot of \(name)"), "doc.on.doc") {
                        library.copyScreenshot(of: id)
                    }
                }
            } else if !library.busy.contains(id) {
                let duplicate: @MainActor () -> Void = {
                    Task { await library.duplicateAnnounced(machine) }
                }
                // A template is not started: machines are made from it.
                if machine.template == true {
                    add("from-template", String(localized: "New Machine from \(name)"), "plus.square.on.square", duplicate)
                } else {
                    add("start", library.isSuspended(machine) ? String(localized: "Resume \(name)")
                        : String(localized: "Start \(name)"), "play.fill", shortcut: "⌘R") { library.start(machine) }
                    add("duplicate", String(localized: "Duplicate \(name)"), "plus.square.on.square", shortcut: "⌘D", duplicate)
                    if machine.hasControls {
                        add("snapshot", String(localized: "Take Snapshot of \(name)"), "camera", shortcut: "⌘S") {
                            Task { await library.takeSnapshotAnnounced(of: machine) }
                        }
                    }
                }
            }
            add("pin", machine.pinned == true ? String(localized: "Unpin \(name)") : String(localized: "Pin \(name)"),
                machine.pinned == true ? "pin.slash" : "pin") { library.togglePinned(id) }
            if machine.sshCommand() != nil {
                add("ssh", String(localized: "Copy ssh Command for \(name)"), "terminal") { library.copySSHCommand(of: machine) }
            }
            add("open", String(localized: "Go to \(name)"), symbol(machine.system)) { library.page = .machine(id) }
        }
        func app(_ verb: String, _ title: String, _ symbol: String, _ shortcut: String? = nil,
                 _ run: @escaping @MainActor () -> Void) {
            commands.append(Command(id: verb, title: title, symbol: symbol, shortcut: shortcut, run: run))
        }
        // Going to a machine is what the palette is most used for, so those come before the actions.
        commands = commands.filter { $0.id.hasPrefix("open ") } + commands.filter { !$0.id.hasPrefix("open ") }
        app("new", String(localized: "New Machine…"), "plus") { library.creating = true }
        app("add", String(localized: "Use an Existing Disk…"), "externaldrive.badge.plus") { library.adding = true }
        app("all", String(localized: "All Machines"), "square.grid.2x2") { library.page = .overview }
        app("installers", String(localized: "Get an Installer"), "arrow.down.circle") { library.page = .installers }
        app("wifi", String(localized: "Wi-Fi"), "wifi") { connections?.shown = true }
        app("bluetooth", String(localized: "Bluetooth"), "dot.radiowaves.left.and.right") { connections?.shown = true }
        app("settings", String(localized: "Settings…"), "gearshape", "⌘,") { openSettings() }
        app("welcome", String(localized: "Welcome to notvm"), "hand.wave") {
            library.welcoming = true
        }
        app("report", String(localized: "Report a Bug…"), "ladybug") { library.reporting = ReportRequest(mode: .bug) }
        app("logs", String(localized: "Show Logs Folder"), "folder") { Support.showLogs() }
        return commands
    }
}
