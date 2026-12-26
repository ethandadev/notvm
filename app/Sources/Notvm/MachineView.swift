import SwiftUI
import UniformTypeIdentifiers

/// The parts of a machine's page.
enum MachineTab: String, CaseIterable, Identifiable {
    case general = "General"
    case hardware = "Hardware"
    case display = "Display"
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
    static func remembered(for id: UUID, in store: UserDefaults = .standard) -> MachineTab? {
        (store.dictionary(forKey: rememberedKey) as? [String: String])?[id.uuidString].flatMap(MachineTab.init(rawValue:))
    }

    static func remember(_ tab: MachineTab, for id: UUID, in store: UserDefaults = .standard) {
        var kept = (store.dictionary(forKey: rememberedKey) as? [String: String]) ?? [:]
        guard kept[id.uuidString] != tab.rawValue else { return }
        kept[id.uuidString] = tab.rawValue
        store.set(kept, forKey: rememberedKey)
    }

    /// Have the page of a machine open on `tab` next time it is shown, whatever it was left on before: what a machine
    /// remembers is read after the page's own last choice, so both are set.
    static func show(_ tab: MachineTab, for id: UUID, in store: UserDefaults = .standard) {
        store.set(tab.rawValue, forKey: "machineTab")
        remember(tab, for: id, in: store)
    }

    /// The parts the page of `machine` has. Snapshots and the developer options are notvm's own engine's.
    static func tabs(for machine: Machine) -> [MachineTab] {
        machine.system == .macos ? [.general, .hardware, .display, .console] : allCases
    }
}

struct MachineView: View {
    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var still
    @Environment(Connections.self) private var connections: Connections?
    @State var machine: Machine
    @AppStorage("machineTab") private var tab = MachineTab.general
    /// The part whose page is drawn, which follows `tab` a step behind, so that which way it comes in is settled before
    /// it is put in. Nil until the page has appeared.
    @State private var shownTab: MachineTab?
    @State private var forward = true
    @State private var plugged: [USBDevice] = []
    @State private var showingNames = false
    @State private var offeringSSH = false
    @State private var typed = ""
    @State private var choosing: Choice?
    @State private var growing = false
    @State private var copiedPath = false
    @State private var newTag = ""
    @State private var pageHeight: CGFloat = 0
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
    @State private var clearedTail = ""
    @State private var followsConsole = true

    private enum Choice { case installer, share, profile, secondDisk }

    private var running: Bool { library.running.contains(machine.id) }
    @State private var biggerDisk = 0
    private var suspended: Bool { library.isSuspended(machine) }
    /// A saved machine can only be resumed with the hardware and disk it was saved with.
    private var frozen: Bool { !running && suspended }
    private var notes: Binding<String> {
        Binding { machine.notes ?? "" } set: { machine.notes = $0.isEmpty ? nil : $0 }
    }
    private let cores = ProcessInfo.processInfo.processorCount
    private let memory = Int(ProcessInfo.processInfo.physicalMemory >> 30)

    private var tabs: [MachineTab] { MachineTab.tabs(for: machine) }
    private static let diskRow = "disk"

    var body: some View {
        VStack(spacing: 0) {
            MachineHeader(machine: machine, compact: pageHeight < 780)
            // Above the tabs, not between them and the settings, which scroll under the tabs.
            InstalledBanner(machine: machine).id(machine.id)
            HealthStrip(machine: machine, makeBigger: { (tab, showingDisk) = (.general, true) })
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
                        if frozen && (page == .general || page == .hardware || page == .display || page == .advanced) {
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
            default: machine.installer = url.path
            }
        }
        // The window is still named for the machine, but the name is not written twice: the header has it, large.
        .navigationTitle(machine.name)
        .toolbar(removing: .title)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .toolbar { if running && machine.hasControls { MachineTools(library: library, machine: machine) } }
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

    @ViewBuilder private var general: some View {
        ChecklistSection(machine: machine) { step in
            if step == .snapshot { tab = .snapshots }
        }
        Section("Identity") {
            TextField("Name", text: $machine.name)
            // Under the field as it is typed, where a notice for each letter would not do.
            if MachineNaming.isTaken(machine.name, in: library.machines.filter { $0.id != machine.id }.map(\.name)) {
                Label("Another machine is also called “\(machine.name)”.", systemImage: "exclamationmark.triangle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            LookPicker(machine: $machine)
            Picker("System", selection: $machine.system) {
                ForEach(Machine.System.allCases) { Text($0.rawValue).tag($0) }
            }
            .disabled(frozen)
            tagsRow
            TextField("Notes", text: notes, prompt: Text("Anything worth remembering about this machine"),
                      axis: .vertical)
                .lineLimit(1...6)
        }
        Section {
            LabeledContent("Disk") {
                HStack(spacing: Space.small) {
                    Text(machine.disk).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                    Button {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(machine.disk, forType: .string)
                        copiedPath = true
                        // The tick is all that shows it, which is not heard.
                        AccessibilityNotification.Announcement(String(localized: "Copied")).post()
                    } label: {
                        Image(systemName: copiedPath ? "checkmark" : "doc.on.doc").frame(width: 20, height: 20)
                            .contentShape(.rect)
                            .contentTransition(.symbolEffect(.replace))
                    }
                    .buttonStyle(.borderless)
                    .help("Copy the disk’s path")
                    .accessibilityLabel(copiedPath ? "Copied" : "Copy the disk’s path")
                    .task(id: copiedPath) {
                        guard copiedPath else { return }
                        try? await Task.sleep(for: .seconds(1.5))
                        copiedPath = false
                    }
                    Button { reveal(URL(fileURLWithPath: machine.disk)) } label: {
                        Image(systemName: "folder").frame(width: 20, height: 20).contentShape(.rect)
                    }
                    .buttonStyle(.borderless)
                    .help("Show the disk in Finder")
                    .accessibilityLabel("Show the disk in Finder")
                }
            }
            if let space = DiskSpace(machine.disk) {
                LabeledContent("Space", value: space.label)
                    .id(Self.diskRow)
                if !running, !suspended {
                    let size = biggerDisk == 0 ? Int(space.size >> 30) : biggerDisk
                    ValueStepper(title: "Make the disk bigger", shown: "\(size) GB",
                                 value: Binding(get: { size }, set: { biggerDisk = $0 }),
                                 range: 1...4096, step: 16)
                    if biggerDisk > Int(space.size >> 30) {
                        Button("Grow to \(biggerDisk) GB…") { growing = true }
                            .confirmationDialog("Make the disk \(biggerDisk) GB?", isPresented: $growing) {
                                Button("Grow") {
                                    let size = biggerDisk
                                    Task { await library.growSafely(machine, toGigabytes: size) }
                                    biggerDisk = 0
                                }
                            } message: {
                                Text("A disk cannot be made smaller again.")
                            }
                        Text("Then tell the system inside to use the room (for example with its disk tool).")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            if library.canEjectSticks(machine.id) {
                LabeledContent("USB sticks of files") {
                    Button("Eject USB Sticks") { Task { await library.ejectSticks(machine.id) } }
                        .help(Library.ejectHelp)
                }
            }
            if machine.canForwardPorts { PortsRow(machine: $machine, running: running, frozen: frozen) }
        } header: {
            Text("Storage and access")
        }
        Section {
            Toggle("Start when notvm opens", isOn: flag(\.startWithApp))
                .disabled(machine.template == true)
            quietSettings
            Toggle("Use as a template", isOn: flag(\.template))
                .disabled(running)
            if machine.template == true {
                Text("A template is not started. Use New Machine from Template to make copies; they take no extra room until they change.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        } header: {
            Text("Startup and idle")
        } footer: {
            Text("Nothing here changes what is inside the machine.")
        }
        if machine.hasControls { DiskUsageSection(machine: machine) }
        extras
        Section {
            HStack {
                Button(machine.template == true ? "New Machine from Template" : "Duplicate",
                       systemImage: "plus.square.on.square") {
                    Task { await library.duplicateAnnounced(machine) }
                }
                .disabled(running || library.busy.contains(machine.id))
                Button("Export…", systemImage: "square.and.arrow.up") { library.exportWithPanel(machine) }
                    .disabled(running || library.busy.contains(machine.id))
                    .help("Save the machine as one file, which notvm on another Mac can open")
            }
        } header: {
            Text("Copy and share")
        } footer: {
            if running { Text("Shut the machine down first.") }
        }
        // Apart from the rest, so that it is not reached for by mistake.
        Section {
            Button("Remove…", role: .destructive) { library.removing = machine }
                .disabled(running || library.busy.contains(machine.id))
        } footer: {
            Text("Asks you to confirm first.")
        }
    }

    /// What the machine is given from outside: images, folders, devices and how its disk behaves.
    @ViewBuilder private var extras: some View {
        Section {
            attachment("Installer image", path: machine.installer, choose: .installer, removal: "Eject") {
                machine.installer = nil
            }
            if machine.system != .macos {
                attachment("Second disk", path: machine.secondDisk, choose: .secondDisk, removal: "Detach") {
                    machine.secondDisk = nil
                }
                let others = library.alsoUsingSecondDisk(of: machine)
                if !others.isEmpty {
                    let names = others.map { "“\($0.name)”" }.formatted(.list(type: .and))
                    Text("This second disk is also used by \(names).").font(.caption).foregroundStyle(.secondary)
                }
                if machine.secondDisk == nil {
                    Button("Make a new 64 GB second disk") { library.addSecondDisk(to: machine, gigabytes: 64) }
                        .disabled(running || library.busy.contains(machine.id))
                } else if machine.disposable == true {
                    Text("Left out while changes are thrown away.").font(.caption).foregroundStyle(.secondary)
                }
            }
            attachment("Shared folder", path: machine.share, choose: .share, removal: "Stop Sharing") {
                machine.share = nil
            }
            if machine.share != nil {
                Toggle("The machine may change the folder", isOn: flag(\.shareWritable))
                shareHelp
            }
            // A Mac machine's network is Apple's, where notvm has nothing to answer with.
            if machine.system != .macos {
                Toggle("Share the clipboard and files", isOn: flag(\.helper))
                if machine.helper == true { helperHelp }
                Toggle("Offer this Mac’s printers", isOn: flag(\.printing))
                if machine.printing == true {
                    Text(printerHelp).font(.caption).textSelection(.enabled)
                    Toggle("Open printed documents in Preview", isOn: flag(\.printingOpens))
                    Text("Printed documents are saved in Documents ▸ notvm Prints. Opening one hands a file the machine made to this Mac’s PDF and image code, so it is off unless you turn it on.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            if machine.hasUSB {
                Picker("USB device from this Mac", selection: $machine.advanced.usbDevice) {
                    Text("None").tag("")
                    ForEach(plugged) { Text($0.name).tag($0.id) }
                    // Chosen, and not plugged in just now.
                    if !machine.advanced.usbDevice.isEmpty,
                       !plugged.contains(where: { $0.id == machine.advanced.usbDevice }) {
                        Text("\(machine.advanced.usbDevice) (not plugged in)").tag(machine.advanced.usbDevice)
                    }
                }
                .task { plugged = await library.usbDevices() }
                .help("The machine takes the device over while it runs: a security key, a serial adapter, or a Bluetooth or Wi-Fi stick plugged into the Mac. The Mac’s own Wi-Fi and Bluetooth cannot be handed over. macOS keeps some devices for itself.")
            }
        } header: {
            Text("Extras")
        }
        .disabled(frozen)
        if machine.system != .macos {
            Section {
                Toggle("Discard changes when it shuts down", isOn: flag(\.disposable))
                if machine.isThrowaway {
                    Text("Made to try an image: deleted, disk and all, when it powers off. Turning this off keeps the machine, but not what was done before its next start.")
                        .font(.caption).foregroundStyle(.secondary)
                } else if machine.disposable == true {
                    Text("Anything done in the machine is lost when it powers off. The disk stays as it was before it started.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            } header: {
                Text("Disk behavior")
            } footer: {
                if machine.disposable != true {
                    Text("Off, everything done in the machine is kept on its disk.")
                }
            }
            .disabled(frozen)
        }
    }

    /// The machine's own labels, as chips that can be taken off, and a field to add one: Return or a comma ends it.
    private var tagsRow: some View {
        LabeledContent("Tags") {
            VStack(alignment: .trailing, spacing: Space.small) {
                if let tags = machine.tags, !tags.isEmpty {
                    Flow(spacing: Space.small, alignment: .trailing) {
                        ForEach(tags, id: \.self) { tag in
                            HStack(spacing: 0) {
                                Text(tag)
                                Button {
                                    machine.tags = Machine.removing(tag: tag, from: machine.tags)
                                } label: {
                                    Image(systemName: "xmark").font(.caption2.weight(.bold))
                                        .frame(width: 20, height: 20)
                                        .contentShape(.rect)
                                }
                                .buttonStyle(.borderless)
                                .accessibilityLabel("Remove the tag \(tag)")
                            }
                            .font(.callout)
                            // Little on the cross's side: its own square is the room there.
                            .padding(.leading, 8)
                            .padding(.trailing, 2)
                            .padding(.vertical, 1)
                            .background(.quaternary.opacity(0.6), in: .capsule)
                            .contrastEdge(Capsule(style: .circular))
                        }
                    }
                }
                TextField("Add a tag", text: $newTag, prompt: Text("Add a tag"))
                    .labelsHidden()
                    .multilineTextAlignment(.trailing)
                    .onSubmit { addTags() }
                    .onChange(of: newTag) { _, typed in if typed.contains(",") { addTags() } }
                    .help("Your own labels for the machine, such as work or testing. Press Return or type a comma to add one.")
            }
        }
    }

    private func addTags() {
        machine.tags = Machine.adding(tags: newTag, to: machine.tags)
        newTag = ""
    }

    @ViewBuilder private var hardwareTab: some View {
                Section {
                    ValueStepper(title: "Processor cores", shown: String(localized: "\(machine.cpus) of \(cores)"),
                                 value: $machine.cpus, range: 1...cores)
                    ValueStepper(title: "Memory", shown: String(localized: "\(machine.memoryGB) GB of \(memory) GB"),
                                 value: $machine.memoryGB, range: 2...max(2, Machine.mostMemoryGB), step: 2)
                    if machine.system != .windows && machine.system != .macos {
                        Toggle("Give unused memory back to the Mac (Linux)", isOn: flag(\.returnMemory))
                    }
                    if machine.system != .macos {
                        Toggle("Run at low priority (slower, keeps the Mac responsive)", isOn: flag(\.background))
                        Picker("Which of the Mac’s cores to use", selection: Binding(
                            get: { machine.cores ?? .any },
                            set: { machine.cores = $0 == .any ? nil : $0 }
                        )) {
                            ForEach(Machine.Cores.allCases) { Text($0.label).tag($0) }
                        }
                        Toggle("Use efficiency cores while the Mac is on battery", isOn: flag(\.batterySaver))
                    }
                } header: {
                    Text("Performance")
                } footer: {
                    if machine.system != .macos {
                        Text("Low priority and efficiency cores slow the machine down in return for leaving the Mac’s fast cores to your other apps.")
                    }
                }
                .disabled(frozen)
                Section("Network") {
                    LabeledContent {
                        Button("Mac Connections…") { connections?.shown = true }
                    } label: {
                        Text("Uses this Mac’s connection, shown as Ethernet. Wi-Fi and Bluetooth are the Mac’s to manage.")
                            .font(.callout).foregroundStyle(.secondary)
                    }
                    Toggle("Offline", isOn: flag(\.offline))
                    if machine.system != .macos {
                        speed("Download limit", $machine.downloadLimit)
                        speed("Upload limit", $machine.uploadLimit)
                    }
                }
                .disabled(frozen)
                if machine.system == .custom {
                    Section("Hardware") {
                        Picker("Network", selection: $machine.hardware.network) {
                            ForEach(Machine.Network.allCases) { Text($0.rawValue).tag($0) }
                        }
                        Toggle("Secure Boot", isOn: $machine.hardware.secureBoot)
                        Toggle("Security chip (TPM 2.0)", isOn: $machine.hardware.tpm)
                        Toggle("USB, with keyboard and mouse", isOn: $machine.hardware.usb)
                    }
                    .disabled(frozen)
                }
                if machine.system != .macos {
                    identitySection
                        .disabled(frozen)
                }
    }

    @ViewBuilder private var displayTab: some View {
                Section("Display and sound") {
                    Group {
                        Picker("Resolution", selection: size) {
                            ForEach(ScreenSize.all) { Text($0.label).tag($0) }
                            if let own = ScreenSize.ofThisMac, !ScreenSize.all.contains(own) {
                                Text("\(own.label) (this display)").tag(own)
                            }
                        }
                        Toggle("Sound", isOn: $machine.sound)
                        Toggle("Microphone (the machine can hear you)", isOn: flag(\.microphone))
                            .disabled(!machine.sound)
                        if machine.system != .macos {
                            Toggle("Camera (the machine can see you)", isOn: flag(\.camera))
                                .disabled(!machine.hasUSB)
                        }
                    }
                    .disabled(frozen)
                    Toggle("Start in full screen", isOn: flag(\.fullScreen))
                    Toggle("Setup screen at start (F2 or Delete)", isOn: Binding(
                        get: { machine.setupScreen != false },
                        set: { machine.setupScreen = $0 ? nil : false }))
                    if machine.system != .macos {
                        Toggle("Trackpad as a touchpad (gestures; captures the pointer)", isOn: flag(\.touchpad))
                        Toggle("Capture the mouse (for games and old systems)", isOn: flag(\.captureMouse))
                            .disabled(machine.touchpad == true)
                        Group {
                            if machine.system != .windows {
                                Toggle("Virtual graphics card (needed for a desktop)", isOn: $machine.graphics)
                                Toggle("3D acceleration (experimental)", isOn: $machine.acceleration)
                                    .disabled(!machine.graphics)
                                Toggle("Vulkan (experimental, Linux)", isOn: flag(\.vulkan))
                                    .disabled(!machine.graphics || !machine.acceleration)
                            } else {
                                LabeledContent("3D acceleration", value: "No Windows driver")
                            }
                        }
                        .disabled(frozen)
                    }
                }
                if machine.system != .macos {
                    ImmersiveSettings(startsImmersive: flag(\.immersive), choices: immersion)
                }
    }

    private var immersion: Binding<ImmersiveChoices> {
        Binding { machine.immersiveChoices() } set: { machine.immersion = $0 }
    }

    /// What the console view has room for: the window less the header, the tabs and the controls.
    private var consoleHeight: CGFloat { max(200, pageHeight - 430) }

    @ViewBuilder private var consoleTab: some View {
        let full = library.consoles[machine.id] ?? ""
        let text = ConsoleText.visible(full, after: clearedTail)
        Section {
            Group {
                if !text.isEmpty {
                    ScrollView {
                        Text(text)
                            .font(.system(.caption, design: .monospaced))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    // Opens at the end and follows what is printed, unless that is turned off. A short one starts at
                    // the top.
                    .defaultScrollAnchor(.bottom, for: .initialOffset)
                    .defaultScrollAnchor(followsConsole ? .bottom : nil, for: .sizeChanges)
                    .defaultScrollAnchor(.top, for: .alignment)
                } else {
                    ContentUnavailableView {
                        if full.isEmpty {
                            Label("Nothing yet", systemImage: "terminal")
                        } else {
                            Label("View cleared", systemImage: "terminal")
                        }
                    } description: {
                        if !full.isEmpty {
                            Text("New messages appear here. The log keeps everything.")
                        } else if machine.hasControls {
                            Text("Start-up messages from the machine appear here; its screen is in its own window.")
                        } else {
                            Text("Messages about the machine appear here; its screen is in its own window.")
                        }
                    }
                }
            }
            // The full width of the row, or the words with nothing yet would sit to one side of it.
            .frame(maxWidth: .infinity)
            .frame(height: consoleHeight)
            // One that is off shows what it printed last time.
            .task(id: machine.id) { library.loadConsole(machine.id) }
            // A macOS machine reads nothing typed here.
            if machine.hasControls {
                TextField("Type into the serial console", text: $typed, prompt: Text("Press Return to send"))
                    .labelsHidden()
                    .font(.system(.body, design: .monospaced))
                    .disabled(!library.hasConsole(machine.id))
                    .onSubmit {
                        library.type(typed, into: machine.id)
                        typed = ""
                    }
            }
            let noLog = library.consoles[machine.id] == nil
            HStack(spacing: 8) {
                // A checkbox: a switch ends up floating in the middle of the row, beside the count.
                Toggle("Follow new messages", isOn: $followsConsole)
                    .toggleStyle(.checkbox)
                    .help("Keeps the view at the newest message. Off, it stays where you scrolled to.")
                Spacer()
                Text("\(ConsoleText.lineCount(text)) lines").foregroundStyle(.secondary).monospacedDigit().lineLimit(1)
                Button("Copy All", systemImage: "doc.on.doc") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                    Notices.shared.post(String(localized: "Messages copied"), symbol: "doc.on.doc")
                }
                .disabled(noLog || text.isEmpty)
                Menu {
                    Button("Clear View", systemImage: "eraser") { clearedTail = ConsoleText.tail(of: full) }
                        .help("Hides what has been printed so far. The log file keeps it.")
                        .disabled(noLog || text.isEmpty)
                    Divider()
                    Group {
                        Button("Save Log As…", systemImage: "square.and.arrow.down") { saveLog() }
                        Button("Show Log in Finder", systemImage: "doc.text.magnifyingglass") {
                            reveal(library.log(of: machine.id))
                        }
                    }
                    .disabled(noLog)
                } label: {
                    Label { Text("More for the log") } icon: { Image.roundMenuDots }.labelStyle(.iconOnly)
                }
                .menuStyle(.button)
                .menuIndicator(.hidden)
                .buttonBorderShape(.circle)
                .fixedSize()
                .help("More for the log")
                .accessibilityLabel("More for the log")
            }
        }
    }

    /// Ask where to save a copy of the machine's log, then copy it there.
    private func saveLog() {
        let source = library.log(of: machine.id)
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.log, .plainText]
        panel.nameFieldStringValue = "\(machine.name) \(Date.now.formatted(.iso8601.year().month().day())).log"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            // The panel has already asked about replacing a file that is there.
            if FileManager.default.fileExists(atPath: url.path) { try FileManager.default.removeItem(at: url) }
            try FileManager.default.copyItem(at: source, to: url)
        } catch {
            library.problem = String(localized: "Could not save the log: \(error.localizedDescription)")
        }
    }

    private func speed(_ label: LocalizedStringKey, _ limit: Binding<Int?>) -> some View {
        Picker(label, selection: limit) {
            Text("None").tag(Int?.none)
            ForEach([1, 5, 10, 25, 50, 100, 500], id: \.self) { Text("\($0) Mbit/s").tag(Int?.some($0)) }
        }
        .disabled(machine.offline == true)
    }

    private var identitySection: some View {
        Section("What the machine reports") {
            Toggle("Hide that it is a virtual machine", isOn: flag(\.stealth))
            if machine.hidden {
                if machine.system == .windows {
                    Text("Gives the machine a network of its own and a USB network card, in place of the ones every notvm machine shares. Machines made now already have hardware numbers of their own; turning this on for an older one changes them, and an installed Windows may ask to be activated again. Tried only as far as Windows Setup.")
                        .font(.caption).foregroundStyle(.secondary)
                } else {
                    Text("Leaves out the devices that say they are virtual: memory give-back and direct folder mounting. The screen becomes a USB display adapter, and the shared folder stays reachable over the network. With 3D acceleration on, the machine keeps its virtio graphics adapter instead: it is the one thing a guest can still see is virtual.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            Picker("Laptop model", selection: $machine.names.model) {
                Text("ThinkPad X1 Carbon").tag(String?.none)
                ForEach(Model.all) { Text($0.id).tag(String?.some($0.id)) }
            }
            if let laptop = Model.named(machine.names.model), laptop.preset != nil {
                armLaptopNotes(laptop)
            }
            Toggle("Show all hardware names", isOn: $showingNames.animation(still ? nil : .flow))
            if showingNames {
                name("Maker", \.maker)
                name("Model name", \.product)
                name("Serial number", \.serial)
                name("Processor", \.cpu)
                name("Memory maker", \.memoryMaker)
                name("Disk model", \.disk)
                name("Disk serial number", \.diskSerial)
                TextField("MAC address", text: $machine.advanced.mac, prompt: Text("From the model"))
            }
            if machine.system == .windows {
                Text("Windows may ask to be activated again after its hardware changes names.")
                    .font(.caption).foregroundStyle(.secondary)
            } else if machine.graphics && machine.acceleration {
                graphicsName
            }
        }
    }

    /// What passing for a Snapdragon laptop changes, and what it cannot.
    @ViewBuilder private func armLaptopNotes(_ laptop: Model) -> some View {
        if machine.system == .windows {
            Toggle("Report the laptop’s Qualcomm processor ID", isOn: flag(\.armProcessorID))
            Text("Windows reads the processor’s ID, and this has not been tried with Windows: it may change what Windows installs for the processor. Off, the machine keeps an Apple core’s ID.")
                .font(.caption).foregroundStyle(.secondary)
        } else {
            Text("Reports a Qualcomm Oryon processor ID with the laptop’s names, tried with Linux. The processor’s feature registers, caches and counter stay the Mac’s. A real \(laptop.id) has \(laptop.cpus) cores and \(laptop.memoryGB) GB; a new machine starts with those, and this one keeps its own.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    /// The GPU is named by the drivers inside the machine, so this hands over a line to run there.
    @ViewBuilder private var graphicsName: some View {
        Picker("GPU", selection: gpu) {
            ForEach(GraphicsName.all) { Text($0.name).tag($0.name) }
            if !GraphicsName.all.contains(where: { $0.name == gpu.wrappedValue }) {
                Text(gpu.wrappedValue).tag(gpu.wrappedValue)
            }
        }
        if showingNames {
            name("GPU name", \.gpu)
            name("GPU maker", \.gpuMaker)
        }
        LabeledContent("Rename graphics card") {
            Button("Copy Command") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(machine.names.renameGraphics, forType: .string)
                Notices.shared.post(String(localized: "Command copied"), symbol: "doc.on.doc")
            }
        }
        Text("In the machine, open a terminal, press Command+V and Return, then restart it.")
            .font(.caption).foregroundStyle(.secondary)
    }

    private var gpu: Binding<String> {
        Binding {
            machine.names.gpu ?? GraphicsName.thisMac.name
        } set: { picked in
            machine.names.gpu = picked
            machine.names.gpuMaker = GraphicsName.all.first { $0.name == picked }?.maker ?? machine.names.gpuMaker
        }
    }

    private func name(_ label: LocalizedStringKey, _ key: WritableKeyPath<Identity, String?>) -> some View {
        TextField(
            label,
            text: Binding {
                machine.names[keyPath: key] ?? ""
            } set: {
                machine.names[keyPath: key] = $0.isEmpty ? nil : $0
            }, prompt: Text("Unchanged"))
    }

    private var developerSection: some View {
        Section("For developers") {
            Group {
                TextField("Port forwarding", text: $machine.advanced.forward, prompt: Text("2222:22, 8080:80"))
                    .onSubmit { library.forwardNewPorts(of: machine) }
                    .help("Ports added while the machine runs open when you press Return. Removed ones close when it next starts.")
                TextField("MAC address", text: $machine.advanced.mac, prompt: Text("From the hardware profile"))
                TextField("USB device", text: $machine.advanced.usbDevice, prompt: Text("Vendor and product ID, like 1050:0407"))
                startAtDate
                attachment("Hardware profile", path: machine.advanced.profile, choose: .profile, removal: "Detach") {
                    machine.advanced.profile = nil
                }
                Toggle("Capture network traffic (.pcap)", isOn: $machine.advanced.capture)
                Toggle("Boot timings and exit counts", isOn: $machine.advanced.timings)
                Toggle("Debug log", isOn: flag(\.advanced.debugLog))
                    .help("Adds what notvm does to this machine’s log. Settings can turn it on for every machine.")
                    .onChange(of: machine.advanced.debugLog) { library.applyDebugLog(machine) }
                if machine.system != .macos {
                    Toggle("Confine the machine’s process (macOS sandbox)", isOn: Binding(
                        get: { machine.advanced.sandbox != false },
                        set: { machine.advanced.sandbox = $0 ? nil : false }))
                        .help("The process that runs the machine can then open only the files the machine was given, so a machine that gets out of its virtual hardware still finds none of yours. Turn it off only for a machine that does not work with it on; dropping a file on the window needs it off.")
                }
                TextField("More options", text: $machine.advanced.options, prompt: Text("--no-audio"))
                // On a line of its own, from the left: beside its name it was a ragged column against the right edge.
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("Command")
                        Spacer()
                        Button("Copy") { library.copyCommandLine(machine) }
                            .accessibilityLabel("Copy Command")
                            .help("Copy Command")
                    }
                    Text(library.commandLine(machine))
                        .font(.system(.caption, design: .monospaced))
                        .textSelection(.enabled)
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(12)
                        .background(.quaternary.opacity(0.6), in: .rect(cornerRadius: Corner.inner))
                        .contrastEdge(.rect(cornerRadius: Corner.inner))
                }
                LabeledContent("Show in Finder") {
                    HStack(spacing: 8) {
                        Button("Log") { reveal(library.log(of: machine.id)) }
                            .accessibilityLabel("Show Log")
                        Button("Capture") { reveal(library.capture(of: machine.id)) }
                            .accessibilityLabel("Show Capture")
                            .disabled(!machine.advanced.capture)
                            .help(machine.advanced.capture ? "Show the captured traffic in Finder"
                                  : "Turn on Capture network traffic first")
                    }
                }
            }
        }
    }

    /// The date the machine's clock starts at, and what keeps the network from putting it right.
    @ViewBuilder private var startAtDate: some View {
        Toggle("Start at date", isOn: Binding(
            get: { machine.advanced.startDate != nil },
            set: { machine.advanced.startDate = $0 ? machine.advanced.startDate ?? Date() : nil }))
            .help("The machine’s hardware clock starts at a date of your choosing each time the machine starts, rather than now. A suspended machine carries on with the clock it had.")
        if let start = machine.advanced.startDate {
            DatePicker(
                "Date and time",
                selection: Binding(get: { start }, set: { machine.advanced.startDate = $0 }),
                in: Machine.Developer.startDates, displayedComponents: [.date, .hourAndMinute])
            Toggle("Keep the clock at that moment", isOn: Binding(
                get: { machine.advanced.clockFrozen == true },
                set: { machine.advanced.clockFrozen = $0 ? true : nil }))
                .help("Every start then sees the same time. Once the system has read it, its own clock still runs on.")
            Toggle("Block time servers", isOn: Binding(
                get: { machine.advanced.blockTimeServers != false },
                set: { machine.advanced.blockTimeServers = $0 ? nil : false }))
                .help("Drops what the machine sends to time servers (NTP, NTS and the like), which would set its clock right. A website’s answer can still tell it the date, so turn time sync off inside the machine too.")
        }
    }

    private func reveal(_ file: URL) {
        NSWorkspace.shared.activateFileViewerSelecting([file])
    }

    /// A file or folder given to the machine. `removal` says what taking it away does, which never deletes it.
    private func attachment(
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

    /// How to open the shared folder from inside the machine.
    @ViewBuilder private var shareHelp: some View {
        if machine.system == .macos {
            Text("In the machine, open “My Shared Files” in Finder.")
                .font(.caption).foregroundStyle(.secondary)
        } else if !machine.hasNetwork {
            Text("The folder is shared over the network, which this machine has none of.")
                .font(.caption).foregroundStyle(.secondary)
        } else {
            let address = machine.shareAddress ?? "http://, then the router’s address as the machine shows it"
            VStack(alignment: .leading, spacing: 4) {
                Text("In the machine, open \(address)").textSelection(.enabled)
                Text("Windows: in File Explorer, “Map network drive”. Linux: “dav://” in place of “http://” in the file manager. macOS: Finder, “Connect to Server”.")
                    .foregroundStyle(.secondary)
            }
            .font(.caption)
        }
    }

    /// What to run inside the machine for the clipboard and files.
    @ViewBuilder private var helperHelp: some View {
        if !machine.hasNetwork {
            Text("The clipboard and files are shared over the network, which this machine has none of.")
                .font(.caption).foregroundStyle(.secondary)
        } else {
            VStack(alignment: .leading, spacing: 4) {
                if machine.hidden {
                    Text("Start the machine, then run the command the Console tab shows.")
                } else {
                    HelperCommands(machine: machine)
                }
                Text("Drop files on this machine’s page in notvm to send them. Put files in its “To Mac” folder to get them in Downloads.")
                    Text("While it is on, anything in the machine can read what you copy on this Mac and add files to Downloads.")
                    .foregroundStyle(.secondary)
            }
            .font(.caption)
        }
    }

    /// Where the machine adds the printer. A hidden one is on a network of its own.
    private var printerHelp: String {
        if !machine.hasNetwork { return "Printing goes over the network, which this machine has none of." }
        if machine.hidden { return "Start the machine, then add the printer at the address the Console tab shows." }
        return "In the machine, add a network printer at ipp://10.0.2.2:631/ipp/print"
    }

    /// A notification when the machine goes quiet, and suspending it by itself. Both off until asked for; the Mac only
    /// looks at the machine's processor time and window.
    @ViewBuilder private var quietSettings: some View {
        Toggle("Tell me when it finishes working", isOn: Binding(
            get: { machine.notifyWhenQuiet != nil },
            set: { machine.notifyWhenQuiet = $0 ? (machine.notifyWhenQuiet ?? 5) : nil }
        ))
        if let minutes = machine.notifyWhenQuiet {
            ValueStepper(title: "After idle for", shown: String(localized: "\(minutes) min"),
                         value: Binding(get: { minutes }, set: { machine.notifyWhenQuiet = $0 }), range: 1...120)
            Text("A notification while the machine keeps running, once it has been busy and then idle for this long, such as when an install finishes. It goes by the processor time alone, so a machine that waits on the network can look idle.")
                .font(.caption).foregroundStyle(.secondary)
        }
        if machine.hasControls {
            Picker("Suspend by itself", selection: Binding(
                get: { machine.autoSuspend?.when },
                set: { machine.autoSuspend = $0.map { Machine.AutoSuspend(when: $0, minutes: machine.autoSuspend?.minutes ?? 15) } }
            )) {
                Text("Never").tag(Machine.AutoSuspend.When?.none)
                Text("When idle").tag(Machine.AutoSuspend.When?.some(.idle))
                Text("When its window is out of sight").tag(Machine.AutoSuspend.When?.some(.unseen))
            }
            if let rule = machine.autoSuspend {
                ValueStepper(title: "After", shown: String(localized: "\(rule.minutes) min"),
                             value: Binding(get: { rule.minutes }, set: { machine.autoSuspend?.minutes = $0 }),
                             range: Machine.AutoSuspend.minutesRange)
                Text(rule.when == .idle
                     ? "Suspends the machine when its processor time has stayed idle for this long, whether or not anyone is looking. Its work is kept, as with Suspend."
                     : "Suspends the machine when none of its windows has been on the screen (closed, minimized, hidden or on another desktop) for this long, however busy it is. A window the app cannot find never counts.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            macSuspendSettings
        }
    }

    /// Suspending because of the Mac: nobody has used it for a while, or its battery is low. Off until asked for.
    @ViewBuilder private var macSuspendSettings: some View {
        Toggle("Suspend when this Mac is idle", isOn: Binding(
            get: { machine.macSuspend?.idleMinutes != nil },
            set: { on in
                var rule = machine.macSuspend ?? MacSuspend()
                rule.idleMinutes = on ? (rule.idleMinutes ?? MacSuspend.usualIdle) : nil
                machine.macSuspend = rule.isOn ? rule : nil
            }))
        if let minutes = machine.macSuspend?.idleMinutes {
            ValueStepper(title: "After no keyboard or mouse use for", shown: String(localized: "\(minutes) min"),
                         value: Binding(get: { minutes }, set: { machine.macSuspend?.idleMinutes = $0 }),
                         range: MacSuspend.idleRange, step: 5)
        }
        Toggle("Suspend when the battery is low", isOn: Binding(
            get: { machine.macSuspend?.batteryBelow != nil },
            set: { on in
                var rule = machine.macSuspend ?? MacSuspend()
                rule.batteryBelow = on ? (rule.batteryBelow ?? MacSuspend.usualBattery) : nil
                machine.macSuspend = rule.isOn ? rule : nil
            }))
        if let level = machine.macSuspend?.batteryBelow {
            ValueStepper(title: "At or below", shown: "\(level)%",
                         value: Binding(get: { level }, set: { machine.macSuspend?.batteryBelow = $0 }),
                         range: MacSuspend.batteryRange, step: 5)
        }
        if machine.macSuspend?.isOn == true {
            Group {
                if machine.disposable == true {
                    Text("A machine that throws away its changes cannot be suspended, so these do nothing for this one.")
                } else {
                    Text("Looks only at the Mac’s idle time and battery, about every half minute while notvm is open, and never within two minutes of the machine starting. Its work is kept, as with Suspend.")
                }
            }
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    private func flag(_ key: WritableKeyPath<Machine, Bool?>) -> Binding<Bool> {
        Binding {
            machine[keyPath: key] ?? false
        } set: {
            machine[keyPath: key] = $0
        }
    }

    private var size: Binding<ScreenSize> {
        Binding {
            ScreenSize(width: machine.width, height: machine.height)
        } set: {
            (machine.width, machine.height) = ($0.width, $0.height)
        }
    }
}

/// What the console view shows, and how it is cut: the console is the end of a log, and "Clear View" hides what was
/// there by remembering where it ended.
enum ConsoleText {
    private static let tailLength = 300

    /// The last of `full`, enough to find again in what follows it.
    static func tail(of full: String) -> String { String(full.suffix(tailLength)) }

    /// What came after `tail` in `full`. Everything, where the tail is not there (a new run, or a log that has since
    /// moved on by more than the view holds).
    static func visible(_ full: String, after tail: String) -> String {
        guard !tail.isEmpty else { return full }
        guard let found = full.range(of: tail, options: .backwards) else { return full }
        return String(full[found.upperBound...])
    }

    static func lineCount(_ text: String) -> Int {
        text.split(whereSeparator: \.isNewline).count
    }
}

extension Machine {
    static let mostTags = 12
    static let longestTag = 24

    /// `existing` with the tags typed in `text` (separated by commas or line breaks) added: trimmed, cut to a sensible
    /// length, without repeats (capitals aside) and no more than `mostTags`. Nil when none are left.
    static func adding(tags text: String, to existing: [String]?) -> [String]? {
        var found = existing ?? []
        for piece in text.split(whereSeparator: { ",\n".contains($0) }) {
            let tag = String(piece.split(whereSeparator: \.isWhitespace).joined(separator: " ").prefix(longestTag))
                .trimmingCharacters(in: .whitespaces)
            guard !tag.isEmpty, found.count < mostTags,
                  !found.contains(where: { $0.caseInsensitiveCompare(tag) == .orderedSame }) else { continue }
            found.append(tag)
        }
        return found.isEmpty ? nil : found
    }

    static func removing(tag: String, from existing: [String]?) -> [String]? {
        let left = (existing ?? []).filter { $0 != tag }
        return left.isEmpty ? nil : left
    }
}
