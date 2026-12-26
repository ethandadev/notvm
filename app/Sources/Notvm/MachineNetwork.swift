import Foundation

extension Machine {
    /// What a machine's network reaches, where it is not the usual one through the Mac to everywhere.
    enum Reach: String, Codable, CaseIterable, Identifiable {
        /// This Mac and nothing beyond it (`--host-only`).
        case hostOnly
        /// The other machines set to this, and nothing else (`--vm-network`).
        case machines
        var id: String { rawValue }
    }

    /// Whether there is a network adapter with a network behind it, of whatever reach.
    var isConnected: Bool {
        offline != true && !(system == .custom && (hardware.network == .none || (hardware.network == .usb && !hardware.usb)))
    }

    /// The other machines of `machines` on the private network, by name.
    func neighbours(in machines: [Machine]) -> [String] {
        machines.filter { $0.id != id && $0.system != .macos && $0.reach == .machines && $0.isConnected }.map(\.name)
    }
}
