import SwiftUI
import SystemConfiguration

/// The Network part of a machine's page.
extension MachineView {
    @ViewBuilder var networkTab: some View {
        Section("Network") {
            LabeledContent {
                Button("Mac Connections…") { connections?.shown = true }
            } label: {
                Text("Uses this Mac’s connection, shown as Ethernet. Wi-Fi and Bluetooth are the Mac’s to manage.")
                    .font(.callout).foregroundStyle(.secondary)
            }
            Toggle("Offline", isOn: flag(\.offline))
            if machine.system != .macos {
                reach
                speed("Download limit", $machine.downloadLimit)
                speed("Upload limit", $machine.uploadLimit)
            }
        }
        .disabled(frozen)
        if machine.system != .macos {
            Section {
                DisclosureGroup("Advanced") { BridgedCommand(machine: machine) }
            }
        }
    }

    /// What the network reaches, and the shared folder where one is served over it.
    private var reach: some View {
        Picker(selection: $machine.reach) {
            Text("Everything this Mac does").tag(Machine.Reach?.none)
            Text("Only this Mac (host-only)").tag(Machine.Reach?.some(.hostOnly))
            Text("Only other machines (private)").tag(Machine.Reach?.some(.machines))
        } label: {
            Text("Reaches")
            if !reachWords.isEmpty { Text(verbatim: reachWords) }
        }
        .disabled(!machine.isConnected)
    }

    /// Under the choice, in its own row. One text, as a row makes each further one smaller.
    private var reachWords: String {
        var words: [String] = []
        if machine.isConnected, machine.reach == .hostOnly {
            words.append(String(localized: "The machine can talk to this Mac and to nothing beyond it, the internet included."))
        }
        if machine.isConnected, machine.reach == .machines {
            words.append(String(localized: "Machines set to this reach only each other, and you give them their addresses inside them."))
            let others = machine.neighbours(in: library.machines)
            words.append(others.isEmpty
                ? String(localized: "No other machine is on it yet.")
                : String(localized: "Also on it: \(others.formatted(.list(type: .and)))."))
        }
        if let share = machine.share, machine.hasNetwork {
            let folder = URL(fileURLWithPath: share).lastPathComponent
            words.append(String(localized: "The shared folder “\(folder)” is served to this machine over this network."))
        }
        return words.joined(separator: " ")
    }

    private func speed(_ label: LocalizedStringKey, _ limit: Binding<Int?>) -> some View {
        Picker(label, selection: limit) {
            Text("None").tag(Int?.none)
            ForEach([1, 5, 10, 25, 50, 100, 500], id: \.self) { Text("\($0) Mbit/s").tag(Int?.some($0)) }
        }
        .disabled(machine.offline == true || machine.reach == .machines)
    }
}

/// Bridging takes an administrator, which the app never asks to be: it hands over the command instead.
private struct BridgedCommand: View {
    let machine: Machine
    @Environment(Library.self) private var library
    @State private var interfaces: [(id: String, name: String)] = []
    @State private var picked = ""

    var body: some View {
        Text("Putting the machine on your own network (bridged) needs an administrator, so notvm does not start it: run the copied command in Terminal.")
            .font(.caption).foregroundStyle(.secondary)
        if machine.hidden {
            Text("A machine that hides that it is virtual cannot be bridged.")
                .font(.caption).foregroundStyle(.secondary)
        } else if !machine.isConnected {
            Text("A machine with no network cannot be bridged.")
                .font(.caption).foregroundStyle(.secondary)
        } else {
            Picker("Bridge to", selection: $picked) {
                ForEach(interfaces, id: \.id) { Text(verbatim: "\($0.name) (\($0.id))").tag($0.id) }
            }
            .task {
                interfaces = Self.ofThisMac()
                if picked.isEmpty {
                    picked = Machine.bridgeChoice(of: interfaces.map(\.id), primary: Self.primary()) ?? ""
                }
            }
            LabeledContent("Without port forwards, printers or a network shared folder") {
                Button("Copy Command") { library.copyCommandLine(machine, bridge: picked) }
                    .accessibilityLabel("Copy Bridge Command")
                    .disabled(picked.isEmpty || library.isSuspended(machine))
            }
        }
    }

    /// The interface the Mac's own connection goes through. A VPN's is not among those a bridge can be made to.
    private static func primary() -> String? {
        let global = SCDynamicStoreCopyValue(nil, "State:/Network/Global/IPv4" as CFString) as? [String: Any]
        return global?["PrimaryInterface"] as? String
    }

    /// The Mac's network interfaces, by the names `--bridge` takes.
    private static func ofThisMac() -> [(id: String, name: String)] {
        (SCNetworkInterfaceCopyAll() as? [SCNetworkInterface] ?? []).compactMap { interface in
            guard let id = SCNetworkInterfaceGetBSDName(interface) as String? else { return nil }
            return (id, SCNetworkInterfaceGetLocalizedDisplayName(interface) as String? ?? id)
        }
    }
}
