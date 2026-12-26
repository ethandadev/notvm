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
                speed("Download limit", $machine.downloadLimit)
                speed("Upload limit", $machine.uploadLimit)
            }
        }
        .disabled(frozen)
    }

    private func speed(_ label: LocalizedStringKey, _ limit: Binding<Int?>) -> some View {
        Picker(label, selection: limit) {
            Text("None").tag(Int?.none)
            ForEach([1, 5, 10, 25, 50, 100, 500], id: \.self) { Text("\($0) Mbit/s").tag(Int?.some($0)) }
        }
        .disabled(machine.offline == true)
    }
}
