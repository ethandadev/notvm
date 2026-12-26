import SwiftUI

/// The Hardware part of a machine's page.
extension MachineView {
    @ViewBuilder var hardwareTab: some View {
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
}
