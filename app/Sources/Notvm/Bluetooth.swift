import IOBluetooth
import Observation
import SwiftUI

/// The Mac's Bluetooth. A paired keyboard, mouse or headset serves the machines through the Mac.
@MainActor
@Observable
final class Bluetooth {
    struct Device: Identifiable {
        let id: String
        let name: String
        let symbol: String
        let connected: Bool
        let handle: IOBluetoothDevice
    }

    private(set) var on = false
    private(set) var devices: [Device] = []
    private(set) var busy: Set<String> = []
    var problem: String?

    func refresh() {
        on = IOBluetoothHostController.default()?.powerState == kBluetoothHCIPowerStateON
        let paired = (IOBluetoothDevice.pairedDevices() as? [IOBluetoothDevice]) ?? []
        devices = paired.map { device in
            let symbol: String
            switch Int(device.deviceClassMajor) {
            case kBluetoothDeviceClassMajorAudio: symbol = "headphones"
            case kBluetoothDeviceClassMajorPeripheral: symbol = "keyboard"
            case kBluetoothDeviceClassMajorPhone: symbol = "iphone"
            case kBluetoothDeviceClassMajorComputer: symbol = "laptopcomputer"
            default: symbol = "dot.radiowaves.left.and.right"
            }
            return Device(id: device.addressString ?? UUID().uuidString, name: device.name ?? "Unnamed",
                          symbol: symbol, connected: device.isConnected(), handle: device)
        }.sorted { ($0.connected ? 0 : 1, $0.name) < ($1.connected ? 0 : 1, $1.name) }
        // A device that was paired more than once is listed once, the connected entry first.
        var seen = Set<String>()
        devices.removeAll { !seen.insert($0.name).inserted }
    }

    func toggle(_ device: Device) {
        busy.insert(device.id)
        // Both calls block until the device answers or times out.
        let handle = device.handle, id = device.id, name = device.name, connected = device.connected
        Task.detached {
            let status = connected ? handle.closeConnection() : handle.openConnection()
            await self.done(id, name: name, failed: status != kIOReturnSuccess)
        }
    }

    private func done(_ id: String, name: String, failed: Bool) {
        busy.remove(id)
        if failed { problem = String(localized: "“\(name)” did not answer.") }
        refresh()
    }
}

struct BluetoothView: View {
    @Environment(Bluetooth.self) private var bluetooth

    var body: some View {
        @Bindable var bluetooth = bluetooth
        Form {
            Section {
                LabeledContent("Bluetooth", value: bluetooth.on ? "On" : "Off")
                Button("Open Bluetooth Settings") { open("x-apple.systempreferences:com.apple.BluetoothSettings") }
            } footer: {
                Text("Keyboards, mice and headsets connected to the Mac work in running machines. Pair new ones in "
                    + "System Settings.")
                    .foregroundStyle(.secondary)
            }
            Section("Paired devices") {
                if bluetooth.devices.isEmpty { Text("None").foregroundStyle(.secondary) }
                ForEach(bluetooth.devices) { device in
                    HStack {
                        Image(systemName: device.symbol).frame(width: 22)
                        Text(device.name)
                        if device.connected { Text("Connected").font(.caption).foregroundStyle(.secondary) }
                        Spacer()
                        if bluetooth.busy.contains(device.id) {
                            ProgressView().controlSize(.small)
                        } else {
                            Button(device.connected ? "Disconnect" : "Connect") { bluetooth.toggle(device) }
                                .disabled(!bluetooth.on)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Bluetooth")
        .onAppear { bluetooth.refresh() }
        .alert("Bluetooth",
               isPresented: Binding(get: { bluetooth.problem != nil }, set: { if !$0 { bluetooth.problem = nil } })) {
        } message: {
            Text(bluetooth.problem ?? "")
        }
    }
}
