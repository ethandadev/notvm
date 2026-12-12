import SwiftUI

struct MachineView: View {
    @Environment(Library.self) private var library
    @State var machine: Machine
    @State private var showingConsole = false
    @State private var showingAdvanced = false
    @State private var showingNames = false
    @State private var typed = ""
    @State private var choosing: Choice?

    @State private var discarding = false
    @State private var growing = false

    private enum Choice { case installer, share, profile }

    private var running: Bool { library.running.contains(machine.id) }
    @State private var biggerDisk = 0
    private var paused: Bool { library.statuses[machine.id]?.paused == true }
    private var suspended: Bool { library.isSuspended(machine) }
    /// A saved machine can only be resumed with the hardware and disk it was saved with.
    private var frozen: Bool { !running && suspended }
    private var notes: Binding<String> {
        Binding { machine.notes ?? "" } set: { machine.notes = $0.isEmpty ? nil : $0 }
    }
    private let cores = ProcessInfo.processInfo.processorCount
    private let memory = Int(ProcessInfo.processInfo.physicalMemory >> 30)

    var body: some View {
        VStack(spacing: 0) {
            header
            Form {
                if running || library.pictures[machine.id] != nil {
                    Section {
                        ScreenPreview(machine: machine).frame(maxWidth: .infinity, maxHeight: 300)
                        if running {
                            UsageLine(machine: machine)
                            ViewThatFits(in: .horizontal) {
                                HStack {
                                    windowActions
                                    machineActions
                                }
                                VStack(alignment: .leading) {
                                    HStack { windowActions }
                                    HStack { machineActions }
                                }
                            }
                        }
                    }
                }
                if frozen {
                    Section {
                        Label("This machine is suspended. To change its hardware or disk, first resume it and shut it "
                              + "down, or discard its saved state.", systemImage: "moon.zzz")
                            .foregroundStyle(.secondary)
                    }
                }
                Section("Performance") {
                    Stepper(value: $machine.cpus, in: 1...cores) {
                        LabeledContent("Processor cores", value: "\(machine.cpus) of \(cores)")
                    }
                    Stepper(value: $machine.memoryGB, in: 2...max(2, Machine.mostMemoryGB), step: 2) {
                        LabeledContent("Memory", value: "\(machine.memoryGB) GB of \(memory) GB")
                    }
                    if machine.system != .windows {
                        Toggle("Give unused memory back to the Mac (Linux)", isOn: flag(\.returnMemory))
                    }
                    Toggle("Run quietly (slower, leaves the Mac responsive)", isOn: flag(\.background))
                }
                .disabled(frozen)
                Section("Network") {
                    Toggle("Offline", isOn: flag(\.offline))
                    speed("Download limit", $machine.downloadLimit)
                    speed("Upload limit", $machine.uploadLimit)
                }
                .disabled(frozen)
                Section("Display and sound") {
                    Group {
                        Picker("Resolution", selection: size) {
                            ForEach(ScreenSize.all) { Text($0.label).tag($0) }
                        }
                        Toggle("Sound", isOn: $machine.sound)
                        Toggle("Microphone (the machine can hear you)", isOn: flag(\.microphone))
                            .disabled(!machine.sound)
                        Toggle("Camera (the machine can see you)", isOn: flag(\.camera))
                            .disabled(!machine.hasUSB)
                    }
                    .disabled(frozen)
                    Toggle("Start in full screen", isOn: flag(\.fullScreen))
                    Toggle("Start in immersive mode", isOn: flag(\.immersive))
                        .help("The whole display and keyboard go to the machine. \(Shortcut.stored(.immersive).label) gets out.")
                    Toggle("Capture the mouse (for games and old systems)", isOn: flag(\.captureMouse))
                    Group {
                        if machine.system != .windows {
                            Toggle("Graphics adapter (needed for a desktop)", isOn: $machine.graphics)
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
                identitySection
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
                Section("Machine") {
                    TextField("Name", text: $machine.name)
                    Picker("System", selection: $machine.system) {
                        ForEach(Machine.System.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .disabled(frozen)
                    LabeledContent("Disk") {
                        Text(machine.disk).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                    }
                    if let space = DiskSpace(machine.disk) {
                        LabeledContent("Space", value: space.label)
                        if !running, !suspended, URL(fileURLWithPath: machine.disk).pathExtension != "ndisk" {
                            Stepper(value: Binding(get: { biggerDisk == 0 ? Int(space.size >> 30) : biggerDisk },
                                                   set: { biggerDisk = $0 }), in: 1...4096, step: 16) {
                                LabeledContent("Make the disk bigger",
                                               value: "\(biggerDisk == 0 ? Int(space.size >> 30) : biggerDisk) GB")
                            }
                            if biggerDisk > Int(space.size >> 30) {
                                Button("Grow to \(biggerDisk) GB…") { growing = true }
                                    .confirmationDialog("Make the disk \(biggerDisk) GB?", isPresented: $growing) {
                                        Button("Grow") {
                                            library.grow(machine, toGigabytes: biggerDisk)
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
                    Toggle("Start when notvm opens", isOn: flag(\.startWithApp))
                    TextField("Notes", text: notes, axis: .vertical).lineLimit(1...6)
                    HStack {
                        Button("Duplicate") {
                            Task { if let id = await library.duplicate(machine) { library.page = .machine(id) } }
                        }
                        .disabled(running || library.busy.contains(machine.id))
                        Button("Remove…", role: .destructive) { library.removing = machine }
                            .disabled(running || library.busy.contains(machine.id))
                    }
                }
                Section("Extras") {
                    attachment("Installer image", path: machine.installer, choose: .installer) {
                        machine.installer = nil
                    }
                    if machine.system != .windows {
                        attachment("Shared folder", path: machine.share, choose: .share) { machine.share = nil }
                        if machine.share != nil {
                            Toggle("The machine may change the folder", isOn: flag(\.shareWritable))
                        }
                    }
                    Toggle("Throw away changes at power off", isOn: flag(\.disposable))
                }
                .disabled(frozen)
                SnapshotsView(machine: machine)
                developerSection
                    .disabled(frozen)
                Section {
                    DisclosureGroup("Console", isExpanded: $showingConsole) {
                        ScrollView {
                            Text(library.consoles[machine.id] ?? "Nothing yet.")
                                .font(.system(.caption, design: .monospaced))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .defaultScrollAnchor(.bottom)
                        .frame(height: 220)
                        TextField("Type into the serial console", text: $typed, prompt: Text("Press Return to send"))
                            .labelsHidden()
                            .font(.system(.body, design: .monospaced))
                            .disabled(!library.hasConsole(machine.id))
                            .onSubmit {
                                library.type(typed, into: machine.id)
                                typed = ""
                            }
                    }
                }
            }
            .formStyle(.grouped)
        }
        .fileImporter(
            isPresented: Binding(get: { choosing != nil }, set: { if !$0 { choosing = nil } }),
            allowedContentTypes: choosing == .share ? [.folder] : [.data, .diskImage]
        ) { [choice = choosing] result in
            guard case .success(let url) = result else { return }
            switch choice {
            case .share: machine.share = url.path
            case .profile: machine.advanced.profile = url.path
            default: machine.installer = url.path
            }
        }
        .navigationTitle(machine.name)
        .onChange(of: machine) { _, changed in library.update(changed) }
    }

    private var header: some View {
        // The buttons go under the name where the window has no room for both side by side.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 14) {
                identity
                Spacer()
                actions
            }
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 14) { identity }
                actions
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .controlSize(.large)
        .padding(20)
        .confirmationDialog("Discard the saved state of “\(machine.name)”?", isPresented: $discarding) {
            Button("Discard", role: .destructive) { library.discardSavedState(of: machine) }
        } message: {
            Text("Anything not saved inside the machine is lost. This cannot be undone.")
        }
    }

    @ViewBuilder private var identity: some View {
        Image(systemName: symbol(machine.system))
            .font(.system(size: 26))
            .foregroundStyle(.white)
            .frame(width: 54, height: 54)
            .glassEffect(.regular.tint(tint),
                         in: .rect(cornerRadius: 14))
        VStack(alignment: .leading, spacing: 2) {
            Text(machine.name).font(.title2.bold())
            status
        }
    }

    private var actions: some View {
        GlassEffectContainer(spacing: 8) {
            HStack(spacing: 8) {
                if running {
                    Button("Force Stop") { library.stopping = machine.id }.buttonStyle(.glass)
                    Button(paused ? "Resume" : "Pause", systemImage: paused ? "play.fill" : "pause.fill") {
                        library.togglePause(machine.id)
                    }
                    .buttonStyle(.glass)
                    .disabled(library.suspending.contains(machine.id))
                    Button("Suspend", systemImage: "moon.zzz") { library.suspend(machine.id) }
                        .buttonStyle(.glass)
                        .disabled(machine.disposable == true || library.suspending.contains(machine.id))
                        .help("Save the machine as it is and stop it")
                    Button("Shut Down", systemImage: "power") { library.shutDown(machine.id) }
                        .buttonStyle(.glassProminent)
                        .disabled(library.suspending.contains(machine.id))
                } else {
                    if suspended {
                        Button("Discard Saved State…") { discarding = true }
                            .buttonStyle(.glass)
                            .help("Start afresh next time, losing what was not saved in the machine")
                    }
                    Button(suspended ? "Resume" : "Start", systemImage: "play.fill") { library.start(machine) }
                        .buttonStyle(.glassProminent)
                        .disabled(library.busy.contains(machine.id))
                }
            }
        }
    }

    @ViewBuilder private var windowActions: some View {
        Button("Show Window", systemImage: "macwindow") { library.showWindow(of: machine.id) }
        Button("Immersive", systemImage: "arrow.up.left.and.arrow.down.right") {
            library.enterImmersive(machine.id)
        }
        .disabled(paused)
        .help("Fill the display. \(Shortcut.stored(.immersive).label) brings the Mac back.")
    }

    @ViewBuilder private var machineActions: some View {
        Button("Type Clipboard", systemImage: "keyboard") {
            library.typeClipboard(into: machine.id)
        }
        .disabled(paused)
        Button("Control-Alt-Delete") { library.sendControlAltDelete(machine.id) }
            .disabled(paused)
        Button("Screenshot…", systemImage: "camera") { library.saveScreenshot(of: machine.id) }
    }

    /// What the machine is doing. The colour is on the symbol only, where it need not be read.
    @ViewBuilder private var status: some View {
        HStack(spacing: 5) {
            if library.suspending.contains(machine.id) {
                ProgressView().controlSize(.small)
                Text("Suspending…")
            } else if library.busy.contains(machine.id) {
                ProgressView().controlSize(.small)
                Text("Copying the disk…")
            } else if running {
                Image(systemName: paused ? "pause.fill" : "play.fill")
                    .foregroundStyle(paused ? .orange : .green)
                    .accessibilityHidden(true)
                Text(paused ? "Paused" : "Running. Changes apply at the next start.")
            } else {
                Text(suspended ? "Suspended. Start carries on where it was." : "Stopped")
            }
        }
        .foregroundStyle(.secondary)
    }

    private func speed(_ label: LocalizedStringKey, _ limit: Binding<Int?>) -> some View {
        Picker(label, selection: limit) {
            Text("None").tag(Int?.none)
            ForEach([1, 5, 10, 25, 50, 100, 500], id: \.self) { Text("\($0) Mbit/s").tag(Int?.some($0)) }
        }
        .disabled(machine.offline == true)
    }

    private var identitySection: some View {
        Section("Names") {
            Picker("Laptop model", selection: $machine.names.model) {
                Text("ThinkPad X1 Carbon").tag(String?.none)
                ForEach(Model.all) { Text($0.id).tag(String?.some($0.id)) }
            }
            Toggle("Show every name", isOn: $showingNames.animation())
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
        LabeledContent("To rename it") {
            Button("Copy Command") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(machine.names.renameGraphics, forType: .string)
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
        Section("Advanced") {
            Toggle("Show developer options", isOn: $showingAdvanced.animation())
            if showingAdvanced {
                TextField("Port forwarding", text: $machine.advanced.forward, prompt: Text("2222:22, 8080:80"))
                TextField("MAC address", text: $machine.advanced.mac, prompt: Text("From the hardware profile"))
                TextField("USB device", text: $machine.advanced.usbDevice, prompt: Text("vendor:product, as 1050:0407"))
                attachment("Hardware profile", path: machine.advanced.profile, choose: .profile) {
                    machine.advanced.profile = nil
                }
                Toggle("Capture network traffic (.pcap)", isOn: $machine.advanced.capture)
                Toggle("Boot timings and exit counts", isOn: $machine.advanced.timings)
                TextField("More options", text: $machine.advanced.options, prompt: Text("--no-audio"))
                LabeledContent("Command") {
                    Text(library.commandLine(machine))
                        .font(.system(.caption, design: .monospaced))
                        .textSelection(.enabled)
                }
                HStack {
                    Button("Copy Command") { library.copyCommandLine(machine) }
                    Button("Show Disk in Finder") { reveal(URL(fileURLWithPath: machine.disk)) }
                    Button("Show Log") { reveal(library.log(of: machine.id)) }
                    Button("Show Capture") { reveal(library.capture(of: machine.id)) }
                        .disabled(!machine.advanced.capture)
                }
            }
        }
    }

    private func reveal(_ file: URL) {
        NSWorkspace.shared.activateFileViewerSelecting([file])
    }

    private var tint: Color {
        switch machine.system {
        case .windows: .blue
        case .linux: .indigo
        case .custom: .teal
        }
    }

    private func attachment(
        _ title: LocalizedStringKey, path: String?, choose: Choice, remove: @escaping () -> Void
    ) -> some View {
        LabeledContent(title) {
            if let path {
                Text(URL(fileURLWithPath: path).lastPathComponent).lineLimit(1).truncationMode(.middle).help(path)
                Button("Remove", action: remove)
            } else {
                Button("Choose…") { choosing = choose }
            }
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
