import CoreBluetooth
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
        /// Nil only in a picture of the app.
        let handle: IOBluetoothDevice?
    }

    private(set) var on = false
    /// macOS has been told, in Privacy settings, that notvm may not use Bluetooth. It then lists no device.
    private(set) var refused = false
    private(set) var devices: [Device] = []
    private(set) var busy: Set<String> = []
    var problem: String?

    /// Set for pictures of the app: the Mac's own Bluetooth is neither asked about nor changed.
    @ObservationIgnored var stillLife = false

    /// Show these, for a picture of the app.
    func pose(on: Bool, devices: [(name: String, symbol: String, connected: Bool)], busy: Set<String> = [],
              refused: Bool = false) {
        stillLife = true
        self.on = on
        self.refused = refused
        self.devices = devices.map { Device(id: $0.name, name: $0.name, symbol: $0.symbol, connected: $0.connected, handle: nil) }
        self.busy = busy
    }

    func refresh() {
        guard !stillLife else { return }
        // Asking for the state only reads it: the question to the user is put by the first use of Bluetooth.
        refused = CBManager.authorization == .denied || CBManager.authorization == .restricted
        on = IOBluetoothHostController.default()?.powerState == kBluetoothHCIPowerStateON
        let paired = (IOBluetoothDevice.pairedDevices() as? [IOBluetoothDevice]) ?? []
        devices = paired.map { device in
            let symbol: String
            switch Int(device.deviceClassMajor) {
            case kBluetoothDeviceClassMajorAudio: symbol = "headphones"
            case kBluetoothDeviceClassMajorPeripheral: symbol = Self.peripheralSymbol(minor: device.deviceClassMinor)
            case kBluetoothDeviceClassMajorPhone: symbol = "iphone"
            case kBluetoothDeviceClassMajorComputer: symbol = "laptopcomputer"
            default: symbol = "dot.radiowaves.left.and.right"
            }
            return Device(id: device.addressString ?? UUID().uuidString, name: device.name ?? String(localized: "Unnamed device"),
                          symbol: symbol, connected: device.isConnected(), handle: device)
        }.sorted { ($0.connected ? 0 : 1, $0.name) < ($1.connected ? 0 : 1, $1.name) }
        // A device that was paired more than once is listed once, the connected entry first.
        var seen = Set<String>()
        devices.removeAll { !seen.insert($0.name).inserted }
    }

    /// The picture for a peripheral, from its minor class: two bits say whether it types or points, and the four below
    /// them what else it is. One that says neither is taken for a keyboard.
    nonisolated static func peripheralSymbol(minor: UInt32) -> String {
        switch (minor & 0x30, minor & 0x0F) {
        case (0x20, _): "computermouse"
        case (0, 1), (0, 2): "gamecontroller"
        default: "keyboard"
        }
    }

    func toggle(_ device: Device) {
        guard let handle = device.handle else { return }
        busy.insert(device.id)
        // Both calls block until the device answers or times out.
        let id = device.id, name = device.name, connected = device.connected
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
    var compact = false

    var body: some View {
        Form {
            Section {
                LabeledContent("Bluetooth", value: bluetooth.on ? String(localized: "On") : String(localized: "Off"))
                Button("Open Bluetooth Settings") { open("x-apple.systempreferences:com.apple.BluetoothSettings") }
            } footer: {
                Text("A keyboard, mouse or headset connected to the Mac works in running machines through the Mac. "
                    + "Pair new ones in System Settings.")
                    .foregroundStyle(.secondary)
            }
            if bluetooth.refused {
                Section {
                    Label("macOS doesn’t let notvm use Bluetooth, so no paired devices are listed. Turn notvm on in Privacy & Security, Bluetooth.",
                          systemImage: "exclamationmark.triangle.fill")
                    Button("Open Bluetooth Privacy Settings") {
                        open("x-apple.systempreferences:com.apple.preference.security?Privacy_Bluetooth")
                    }
                }
            }
            if let problem = bluetooth.problem {
                Section {
                    Label(problem, systemImage: "exclamationmark.triangle.fill")
                    Button("OK") { bluetooth.problem = nil }
                }
            }
            Section("Paired devices") {
                if bluetooth.devices.isEmpty, !bluetooth.refused {
                    Text(bluetooth.on ? "No paired devices. Pair one in System Settings."
                         : "Bluetooth is off. Turn it on in System Settings to use paired devices.")
                        .foregroundStyle(.secondary)
                }
                ForEach(bluetooth.devices) { device in
                    HStack {
                        Image(systemName: device.symbol).frame(width: 22).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(device.name).lineLimit(1).truncationMode(.tail)
                            if device.connected { Text("Connected").font(.caption).foregroundStyle(.secondary) }
                        }
                        .help(device.name)
                        Spacer(minLength: 8)
                        if bluetooth.busy.contains(device.id) {
                            ProgressView().controlSize(.small).accessibilityLabel("Working on \(device.name)")
                        } else {
                            Button(device.connected ? "Disconnect" : "Connect") { bluetooth.toggle(device) }
                                .fixedSize()
                                .disabled(!bluetooth.on)
                                .accessibilityLabel(device.connected ? "Disconnect \(device.name)" : "Connect \(device.name)")
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(compact ? .hidden : .automatic)
        .navigationTitle("Bluetooth")
        .onAppear { bluetooth.refresh() }
    }
}
