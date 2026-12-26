import SwiftUI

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
    }

    /// What the network reaches, and the shared folder where one is served over it.
    @ViewBuilder private var reach: some View {
        Group {
            Picker("Reaches", selection: $machine.reach) {
                Text("Everything this Mac does").tag(Machine.Reach?.none)
                Text("Only this Mac (host-only)").tag(Machine.Reach?.some(.hostOnly))
                Text("Only other machines (private)").tag(Machine.Reach?.some(.machines))
            }
            .disabled(!machine.isConnected)
            if machine.isConnected, machine.reach == .hostOnly {
                caption("The machine can talk to this Mac and to nothing beyond it, the internet included.")
            }
            if machine.isConnected, machine.reach == .machines {
                caption("Machines set to this reach only each other, and you give them their addresses inside them.")
                let others = machine.neighbours(in: library.machines)
                if others.isEmpty {
                    caption("No other machine is on it yet.")
                } else {
                    caption("Also on it: \(others.formatted(.list(type: .and))).")
                }
            }
            if let share = machine.share, machine.hasNetwork {
                caption("The shared folder “\(URL(fileURLWithPath: share).lastPathComponent)” is served to this machine over this network.")
            }
        }
    }

    private func caption(_ words: LocalizedStringKey) -> some View {
        Text(words).font(.caption).foregroundStyle(.secondary)
    }

    private func speed(_ label: LocalizedStringKey, _ limit: Binding<Int?>) -> some View {
        Picker(label, selection: limit) {
            Text("None").tag(Int?.none)
            ForEach([1, 5, 10, 25, 50, 100, 500], id: \.self) { Text("\($0) Mbit/s").tag(Int?.some($0)) }
        }
        .disabled(machine.offline == true || machine.reach == .machines)
    }
}
