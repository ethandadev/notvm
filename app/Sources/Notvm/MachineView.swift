import SwiftUI
import UniformTypeIdentifiers

/// The parts of a machine's page.
enum MachineTab: String, CaseIterable, Identifiable {
    case general = "General"
    case hardware = "Hardware"
    case display = "Display"
    case input = "Input"
    case network = "Network"
    case snapshots = "Snapshots"
    case console = "Console"
    case advanced = "Advanced"
    var id: String { rawValue }
    /// Spelled out, so that the string catalog gathers them.
    var title: LocalizedStringKey {
        switch self {
        case .general: "General"
        case .hardware: "Hardware"
        case .display: "Display"
        case .input: "Input"
        case .network: "Network"
        case .snapshots: "Snapshots"
        case .console: "Console"
        case .advanced: "Advanced"
        }
    }

    /// Whether this part lies to the right of `other`, as the tabs are laid out.
    func isAfter(_ other: MachineTab) -> Bool {
        Self.allCases.firstIndex(of: self)! > Self.allCases.firstIndex(of: other)!
    }

    private static let rememberedKey = "machineTabs"

    /// The part of a machine's page that was last open, if one was.
    static func remembered(for id: UUID, in store: UserDefaults = .app) -> MachineTab? {
        (store.dictionary(forKey: rememberedKey) as? [String: String])?[id.uuidString].flatMap(MachineTab.init(rawValue:))
    }

    static func remember(_ tab: MachineTab, for id: UUID, in store: UserDefaults = .app) {
        var kept = (store.dictionary(forKey: rememberedKey) as? [String: String]) ?? [:]
        guard kept[id.uuidString] != tab.rawValue else { return }
        kept[id.uuidString] = tab.rawValue
        store.set(kept, forKey: rememberedKey)
    }

    /// Have the page of a machine open on `tab` next time it is shown, whatever it was left on before: what a machine
    /// remembers is read after the page's own last choice, so both are set.
    static func show(_ tab: MachineTab, for id: UUID, in store: UserDefaults = .app) {
        store.set(tab.rawValue, forKey: "machineTab")
        remember(tab, for: id, in: store)
    }

    /// The parts the page of `machine` has. Snapshots and the developer options are notvm's own engine's.
    static func tabs(for machine: Machine) -> [MachineTab] {
        machine.system == .macos ? [.general, .hardware, .display, .network, .console] : allCases
    }
}

struct MachineView: View {
    @Environment(Library.self) var library
    @Environment(\.accessibilityReduceMotion) var still
    @Environment(Connections.self) var connections: Connections?
    @State var machine: Machine
    @AppStorage("machineTab") var tab = MachineTab.general
    /// The part whose page is drawn, which follows `tab` a step behind, so that which way it comes in is settled before
    /// it is put in. Nil until the page has appeared.
    @State private var shownTab: MachineTab?
    @State private var forward = true
    @State var plugged: [USBDevice] = []
    @State var showingNames = false
    @State private var offeringSSH = false
    @State var typed = ""
    @State private var choosing: Choice?
    @State var growing = false
    @State var copiedPath = false
    @State var newTag = ""
    @State var pageHeight: CGFloat = 0
    /// Set to bring the disk's part of the General tab into view, from a banner that offers to make it bigger.
    @State private var showingDisk = false
    /// Where the keyboard starts on the page: on the page itself, so that no field is given it, with its text selected.
    /// A click on the Name field still gives it focus.
    private enum Focus { case page }
    @FocusState private var focus: Focus?
    /// The tab whose page has had the keyboard and let go of it. The page is a place for the keyboard to start and not a
    /// stop of the Tab key, so it stops being focusable once the keyboard has moved on to a field.
    @State private var pageLeft: MachineTab?
    /// The tab whose page has the keyboard now, so that a page that is being replaced is not taken for one that was left.
    @State private var pageHeld: MachineTab?
    /// What the console view shows after "Clear View": the end of what was there, so that only what follows is shown.
    @State var clearedTail = ""
    @State var followsConsole = true

    enum Choice { case installer, share, profile, secondDisk }

    var running: Bool { library.running.contains(machine.id) }
    @State var biggerDisk = 0
    var suspended: Bool { library.isSuspended(machine) }
    /// A saved machine can only be resumed with the hardware and disk it was saved with.
    var frozen: Bool { !running && suspended }
    var notes: Binding<String> {
        Binding { machine.notes ?? "" } set: { machine.notes = $0.isEmpty ? nil : $0 }
    }
    let cores = ProcessInfo.processInfo.processorCount
    let memory = Int(ProcessInfo.processInfo.physicalMemory >> 30)

    private var tabs: [MachineTab] { MachineTab.tabs(for: machine) }
    static let diskRow = "disk"

    var body: some View {
        VStack(spacing: 0) {
            MachineHeader(machine: machine, compact: pageHeight < 780)
            // Above the tabs, not between them and the settings, which scroll under the tabs.
            InstalledBanner(machine: machine).id(machine.id)
            HealthStrip(machine: machine, makeBigger: { (tab, showingDisk) = (.general, true) })
            ShutdownLaterBanner(machine: machine)
            RoomBanner(machine: machine)
            SentNote(machine: machine)
            SafeStartNote(machine: machine)
            ScrollViewReader { scroll in
                let page = shownTab ?? tab
                // Old and new lie over each other as one gives way, and do not split the height between them.
                ZStack {
                    Form {
                        // Where what it was started with is known, the banner above says when something waits.
                        if running && page != .console && page != .snapshots && library.changesWaiting(machine) == nil {
                            Label("The machine is running. Changes apply at its next start.", systemImage: "info.circle")
                                .foregroundStyle(.secondary)
                        }
                        if frozen && (page == .general || page == .hardware || page == .display || page == .input || page == .network || page == .advanced) {
                            Label("""
                                This machine is suspended. To change its hardware or disk, first resume it and shut it \
                                down, or discard its saved state.
                                """, systemImage: "moon.zzz")
                                .foregroundStyle(.secondary)
                        }
                        switch tabs.contains(page) ? page : .general {
                        case .general:
                            general
                        case .hardware:
                            hardwareTab
                        case .display:
                            displayTab
                        case .input:
                            inputTab
                        case .network:
                            networkTab
                        case .snapshots:
                            SnapshotsView(machine: machine)
                        case .console:
                            consoleTab
                        case .advanced:
                            developerSection
                                .disabled(frozen)
                        }
                    }
                    .formStyle(.grouped)
                    // A grouped form has its own room above, which this takes back to one group's step under the tabs.
                    .contentMargins(.top, -Space.medium, for: .scrollContent)
                    .focusable(pageLeft != page)
                    .focusEffectDisabled()
                    .focused($focus, equals: .page)
                    .defaultFocus($focus, .page)
                    .onChange(of: focus) { old, new in
                        if new == .page {
                            pageHeld = page
                        } else if old == .page, pageHeld == page {
                            pageLeft = page
                        }
                    }
                    // Each section is a view of its own, so that one rises in as the other leaves.
                    .id(page)
                    .transition(.moving(.sideways(forward: forward), still: still))
                }
                .task(id: showingDisk) {
                    guard showingDisk else { return }
                    // Once the tab has come in.
                    try? await Task.sleep(for: .milliseconds(350))
                    scroll.scrollTo(Self.diskRow, anchor: .center)
                    showingDisk = false
                }
            }
            // The tabs float over the settings, which fade as they scroll under them.
            .floatingBar {
                SlidingPicker(values: tabs, selection: $tab) { $0.title }
                    .padding(.horizontal, Space.page)
                    .padding(.top, Space.tight)
                    .padding(.bottom, Space.small)
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { pageHeight = $0 }
        .modifier(MachinePageDrop(machine: machine))
        .fileImporter(
            isPresented: Binding(get: { choosing != nil }, set: { if !$0 { choosing = nil } }),
            allowedContentTypes: choosing == .share ? [.folder] : [.data, .diskImage]
        ) { [choice = choosing] result in
            guard case .success(let url) = result else { return }
            switch choice {
            case .share: machine.share = url.path
            case .profile: machine.advanced.profile = url.path
            case .secondDisk: library.secondDisk(url, for: &machine)
            default: library.installer(url, for: &machine)
            }
        }
        // The window is still named for the machine, but the name is not written twice: the header has it, large.
        .navigationTitle(machine.name)
        .toolbar(removing: .title)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .toolbar { if running && machine.hasControls { MachineTools(library: library, machine: machine) } }
        .toolbar { if library.canSafeStart(machine) { StoppedMachineTools(library: library, machine: machine) } }
        .setUpSSH(machine, offering: $offeringSSH)
        // Also as the page appears: the menu bar may have just opened it.
        .onChange(of: library.sshAsked, initial: true) { _, asked in
            guard asked == machine.id else { return }
            (offeringSSH, library.sshAsked) = (true, nil)
        }
        .onAppear {
            if library.asked == .names { showingNames = true }
            // Each machine opens on the part of its page it was last left on.
            if let saved = MachineTab.remembered(for: machine.id), tabs.contains(saved) { tab = saved }
            // With no animation: the page it opens on has not come from anywhere.
            shownTab = tab
            library.startWatchingMac()
        }
        // However the tab was picked: the tabs, the keys, the checklist, a banner or the command palette.
        .onChange(of: tab) { _, now in
            MachineTab.remember(now, for: machine.id)
            // Coming back to a tab starts the keyboard on its page again.
            pageLeft = nil
            guard let shown = shownTab, shown != now else { return }
            forward = now.isAfter(shown)
            withAnimation(.moves(still: still)) { shownTab = now }
        }
        .task {
            // For a picture of the app: the form has to show the bigger size before it can ask about it.
            guard case .grow(let gigabytes) = library.asked else { return }
            biggerDisk = gigabytes
            try? await Task.sleep(for: .milliseconds(300))
            growing = true
        }
        .onChange(of: machine) { _, changed in library.update(changed) }
        // Changes made elsewhere, such as on resume or from the command palette, show here.
        .onChange(of: library.machines.first { $0.id == machine.id }) { _, listed in
            if let listed, listed != machine { machine = listed }
        }
    }

    func reveal(_ file: URL) {
        NSWorkspace.shared.activateFileViewerSelecting([file])
    }

    /// A file or folder given to the machine. `removal` says what taking it away does, which never deletes it.
    func attachment(
        _ title: LocalizedStringKey, path: String?, choose: Choice, removal: LocalizedStringKey,
        remove: @escaping () -> Void
    ) -> some View {
        LabeledContent(title) {
            if let path {
                Text(URL(fileURLWithPath: path).lastPathComponent).lineLimit(1).truncationMode(.middle).help(path)
                Button(removal, action: remove)
            } else {
                Button("Choose…") { choosing = choose }
            }
        }
    }

    func flag(_ key: WritableKeyPath<Machine, Bool?>) -> Binding<Bool> {
        Binding {
            machine[keyPath: key] ?? false
        } set: {
            machine[keyPath: key] = $0
        }
    }
}
