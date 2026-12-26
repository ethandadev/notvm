import SwiftUI

/// The Advanced part of a machine's page.
extension MachineView {
    var developerSection: some View {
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
}
