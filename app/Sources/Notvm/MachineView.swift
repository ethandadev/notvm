import SwiftUI

struct MachineView: View {
    @Environment(Library.self) private var library
    @State var machine: Machine
    @State private var showingConsole = false
    @State private var removing = false
    @State private var stopping = false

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
                    if machine.system == .linux {
                        Toggle("Graphics adapter (needed for a desktop)", isOn: $machine.graphics)
                        Toggle("3D acceleration (experimental)", isOn: $machine.acceleration)
                            .disabled(!machine.graphics)
                    } else {
                        LabeledContent("3D acceleration", value: "No Windows driver")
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
                    Button("Remove from list…", role: .destructive) { removing = true }.disabled(running)
                }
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
                    }
                }
            }
            .formStyle(.grouped)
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
                .glassEffect(.regular.tint(machine.system == .windows ? .blue : .indigo),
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
                    }
                }
            }
        }
        .controlSize(.large)
        .padding(20)
    }

    private var size: Binding<ScreenSize> {
        Binding {
            ScreenSize(width: machine.width, height: machine.height)
        } set: {
            (machine.width, machine.height) = ($0.width, $0.height)
        }
    }
}
