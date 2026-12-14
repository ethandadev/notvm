import CoreLocation
import CoreWLAN
import Observation
import os
import SwiftUI

/// The Mac's Wi-Fi. Machines reach the network through the Mac, so what is chosen here is what they use.
@MainActor
@Observable
final class WiFi: NSObject, CLLocationManagerDelegate {
    struct Network: Identifiable {
        let name: String
        let signal: Int
        let secured: Bool
        let handle: CWNetwork
        var id: String { name }
    }

    private(set) var available = true
    private(set) var on = false
    private(set) var current: String?
    private(set) var networks: [Network] = []
    private(set) var busy = false
    /// macOS only tells network names to apps that may know the location.
    private(set) var namesAllowed = false
    var problem: String?

    private static let log = Logger(subsystem: "dev.ethanda.notvm", category: "wifi")
    private let location = CLLocationManager()
    private var interface: CWInterface? { CWWiFiClient.shared().interface() }

    override init() {
        super.init()
        location.delegate = self
    }

    /// Set for pictures of the app: the Mac's own Wi-Fi is neither asked about nor changed.
    @ObservationIgnored var stillLife = false

    /// Show these, for a picture of the app.
    func pose(on: Bool, current: String?, networks: [(name: String, signal: Int, secured: Bool)], namesAllowed: Bool) {
        stillLife = true
        (self.on, self.current, self.namesAllowed) = (on, current, namesAllowed)
        self.networks = networks.map { Network(name: $0.name, signal: $0.signal, secured: $0.secured, handle: CWNetwork()) }
    }

    func appear() {
        guard !stillLife else { return }
        if location.authorizationStatus == .notDetermined { location.requestWhenInUseAuthorization() }
        refresh()
        scan()
    }

    nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        Task { @MainActor in
            self.refresh()
            self.scan()
        }
    }

    func refresh() {
        guard !stillLife else { return }
        let status = location.authorizationStatus
        namesAllowed = status == .authorizedAlways
        available = interface != nil
        on = interface?.powerOn() ?? false
        current = interface?.ssid()
    }

    func scan() {
        guard on, !busy, !stillLife else { return }
        busy = true
        Task.detached {
            let result = Result { try CWWiFiClient.shared().interface()?.scanForNetworks(withName: nil) ?? [] }
            await self.scanned(result)
        }
    }

    private func scanned(_ result: Result<Set<CWNetwork>, Error>) {
        busy = false
        refresh()
        switch result {
        case .success(let found):
            // One row for a name, with its strongest access point.
            var best: [String: CWNetwork] = [:]
            for network in found {
                guard let name = network.ssid, !name.isEmpty else { continue }
                if best[name].map({ $0.rssiValue < network.rssiValue }) ?? true { best[name] = network }
            }
            networks = best.map {
                Network(name: $0.key, signal: $0.value.rssiValue, secured: !$0.value.supportsSecurity(.none),
                        handle: $0.value)
            }.sorted { $0.signal > $1.signal }
        case .failure(let error):
            failed(String(localized: "Could not look for networks. Try again."), error)
        }
    }

    /// Say what could not be done in the app's words, and keep the system's for the log.
    private func failed(_ words: String, _ error: Error) {
        Self.log.error("\(error.localizedDescription, privacy: .private)")
        problem = words
    }

    func setPower(_ wanted: Bool) {
        do {
            try interface?.setPower(wanted)
        } catch {
            failed(String(localized: "Could not turn Wi-Fi on or off. Try in System Settings."), error)
        }
        refresh()
        if wanted { scan() } else { networks = [] }
    }

    func join(_ network: Network, password: String) {
        busy = true
        let handle = network.handle, name = network.name, secured = network.secured
        Task.detached {
            let result = Result {
                try CWWiFiClient.shared().interface()?.associate(to: handle, password: password.isEmpty ? nil : password)
            }
            await self.joined(result, name: name, secured: secured)
        }
    }

    private func joined(_ result: Result<Void?, Error>, name: String, secured: Bool) {
        busy = false
        if case .failure(let error) = result { failed(Self.couldNotJoin(name, secured: secured), error) }
        refresh()
    }

    /// What is said of a network that would not be joined. Only one with a password has one to check.
    nonisolated static func couldNotJoin(_ name: String, secured: Bool) -> String {
        secured ? String(localized: "Could not join “\(name)”. Check the password and try again.")
            : String(localized: "Could not join “\(name)”. Try again.")
    }
}

struct WiFiView: View {
    @Environment(WiFi.self) private var wifi
    @State private var joining: WiFi.Network?
    @State private var password = ""
    @FocusState private var typing: Bool

    /// `joining` opens with the password asked for, as in a picture of the app.
    init(joining: WiFi.Network? = nil) {
        _joining = State(initialValue: joining)
    }

    var body: some View {
        @Bindable var wifi = wifi
        Form {
            Section {
                Toggle("Wi-Fi", isOn: Binding(get: { wifi.on }, set: { wifi.setPower($0) }))
                    .disabled(!wifi.available)
                LabeledContent("Connected to", value: wifi.current ?? "—")
            } footer: {
                Text("This is your Mac's Wi-Fi. Running machines use the Mac's connection and show it as wired Ethernet.")
                    .foregroundStyle(.secondary)
            }
            if !wifi.namesAllowed {
                Section {
                    Label("Allow location access for notvm to see network names.", systemImage: "location.slash")
                    Button("Open Privacy Settings") {
                        open("x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices")
                    }
                }
            }
            // Without leave to see the names there is nothing to list, and the section above says why.
            if wifi.namesAllowed || !wifi.networks.isEmpty {
                Section {
                    if wifi.networks.isEmpty { Text(noNetworks).foregroundStyle(.secondary) }
                    ForEach(wifi.networks) { network in
                        HStack {
                            Image(systemName: "wifi", variableValue: strength(network.signal)).frame(width: 22)
                                .accessibilityHidden(true)
                            Text(network.name)
                            if network.secured {
                                Image(systemName: "lock.fill").foregroundStyle(.secondary).accessibilityLabel("Secured")
                            }
                            Spacer()
                            if network.name == wifi.current {
                                Image(systemName: "checkmark").foregroundStyle(.tint).accessibilityLabel("Connected")
                            } else {
                                Button("Join") {
                                    password = ""
                                    if network.secured { joining = network } else { wifi.join(network, password: "") }
                                }
                                .accessibilityLabel("Join \(network.name)")
                            }
                        }
                    }
                } header: {
                    HStack {
                        Text("Networks")
                        if wifi.busy { ProgressView().controlSize(.small) }
                        Spacer()
                        Button("Scan", systemImage: "arrow.clockwise") { wifi.scan() }
                            .labelStyle(.iconOnly).buttonStyle(.borderless).disabled(wifi.busy || !wifi.on)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Wi-Fi")
        .onAppear { wifi.appear() }
        .sheet(item: $joining) { network in
            VStack(alignment: .leading, spacing: 12) {
                Text("Password for “\(network.name)”").font(.headline)
                SecureField("Password", text: $password)
                    .focused($typing)
                HStack {
                    Spacer()
                    Button("Cancel", role: .cancel) { joining = nil }
                        .keyboardShortcut(.cancelAction)
                    Button("Join") {
                        wifi.join(network, password: password)
                        password = ""
                        joining = nil
                    }
                    .keyboardShortcut(.defaultAction).disabled(password.isEmpty)
                }
            }
            .padding(20).frame(width: 340)
            .defaultFocus($typing, true)
        }
        .alert("Wi-Fi", isPresented: Binding(get: { wifi.problem != nil }, set: { if !$0 { wifi.problem = nil } })) {
        } message: {
            Text(wifi.problem ?? "")
        }
    }

    /// Why there is no network to list.
    private var noNetworks: LocalizedStringKey {
        if !wifi.on { "Wi-Fi is off." } else if wifi.busy { "Looking for networks…" } else { "No networks found." }
    }

    private func strength(_ signal: Int) -> Double {
        min(1, max(0.2, Double(signal + 90) / 40))
    }
}

func open(_ address: String) {
    if let url = URL(string: address) { NSWorkspace.shared.open(url) }
}
