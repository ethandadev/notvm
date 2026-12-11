import SwiftUI

struct MachineView: View {
    @Environment(Library.self) private var library
    @State var machine: Machine
    @State private var showingConsole = false
    @State private var showingAdvanced = false
    @State private var typed = ""
    @State private var removing = false
    @State private var stopping = false
    @State private var choosing: Choice?
    /// Shows the machine that was just made from this one.
    var open: (UUID) -> Void = { _ in }

    private enum Choice { case installer, share, profile }

    private var running: Bool { library.running.contains(machine.id) }
    private let cores = ProcessInfo.processInfo.processorCount
    private let memory = Int(ProcessInfo.processInfo.physicalMemory >> 30)

    var body: some View {
        VStack(spacing: 0) {
            header
            Form {
                Section("Performance") {
                    Stepper(value: $machine.cpus, in: 1...cores) {
                        LabeledContent("Processor cores", value: "\(machine.cpus) of \(cores)")
                    }
                    Stepper(value: $machine.memoryGB, in: 2...max(2, memory - 8), step: 2) {
                        LabeledContent("Memory", value: "\(machine.memoryGB) GB of \(memory) GB")
                    }
                }
                Section("Display and sound") {
                    Picker("Resolution", selection: size) {
                        ForEach(ScreenSize.all) { Text($0.label).tag($0) }
                    }
                    Toggle("Sound", isOn: $machine.sound)
                    if machine.system != .windows {
                        Toggle("Graphics adapter (needed for a desktop)", isOn: $machine.graphics)
                        Toggle("3D acceleration (experimental)", isOn: $machine.acceleration)
                            .disabled(!machine.graphics)
                    } else {
                        LabeledContent("3D acceleration", value: "No Windows driver")
                    }
                }
                if machine.system == .custom {
                    Section("Hardware") {
                        Picker("Network", selection: $machine.hardware.network) {
                            ForEach(Machine.Network.allCases) { Text($0.rawValue).tag($0) }
                        }
                        Toggle("Secure Boot", isOn: $machine.hardware.secureBoot)
                        Toggle("Security chip (TPM 2.0)", isOn: $machine.hardware.tpm)
                        Toggle("USB, with keyboard and mouse", isOn: $machine.hardware.usb)
                    }
                }
                Section("Machine") {
                    TextField("Name", text: $machine.name)
                    Picker("System", selection: $machine.system) {
                        ForEach(Machine.System.allCases) { Text($0.rawValue).tag($0) }
                    }
                    LabeledContent("Disk") {
                        Text(machine.disk).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                    }
                    HStack {
                        Button("Duplicate") {
                            Task { if let id = await library.duplicate(machine) { open(id) } }
                        }
                        .disabled(running || library.busy.contains(machine.id))
                        Button("Remove from list…", role: .destructive) { removing = true }.disabled(running)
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
                SnapshotsView(machine: machine)
                developerSection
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
                            .disabled(!running)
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
        .confirmationDialog("Remove “\(machine.name)” from the list?", isPresented: $removing) {
            Button("Remove", role: .destructive) { library.remove(machine.id) }
        } message: {
            Text("The disk image stays where it is.")
        }
        .confirmationDialog("Cut the power of “\(machine.name)”?", isPresented: $stopping) {
            Button("Force stop", role: .destructive) { library.forceStop(machine.id) }
        } message: {
            Text("Work that is not saved is lost, as on a real computer.")
        }
    }

    private var header: some View {
        HStack(spacing: 14) {
            Image(systemName: symbol(machine.system))
                .font(.system(size: 26))
                .foregroundStyle(.white)
                .frame(width: 54, height: 54)
                .glassEffect(.regular.tint(tint),
                             in: .rect(cornerRadius: 14))
            VStack(alignment: .leading, spacing: 2) {
                Text(machine.name).font(.title2.bold())
                Text(running ? "Running. Changes apply at the next start." : "Stopped")
                    .foregroundStyle(running ? Color.green : Color.secondary)
            }
            Spacer()
            GlassEffectContainer(spacing: 8) {
                HStack(spacing: 8) {
                    if running {
                        Button("Force stop") { stopping = true }.buttonStyle(.glass)
                        Button("Shut down", systemImage: "power") { library.shutDown(machine.id) }
                            .buttonStyle(.glassProminent)
                    } else {
                        Button("Start", systemImage: "play.fill") { library.start(machine) }
                            .buttonStyle(.glassProminent)
                            .disabled(library.busy.contains(machine.id))
                    }
                }
            }
        }
        .controlSize(.large)
        .padding(20)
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
                    Button("Copy command") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(library.commandLine(machine), forType: .string)
                    }
                    Button("Show disk in Finder") { reveal(URL(fileURLWithPath: machine.disk)) }
                    Button("Show log") { reveal(library.log(of: machine.id)) }
                    Button("Show capture") { reveal(library.capture(of: machine.id)) }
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
        _ title: String, path: String?, choose: Choice, remove: @escaping () -> Void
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
