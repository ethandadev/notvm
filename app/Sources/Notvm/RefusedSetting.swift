import Foundation

/// A setting that kept a machine from starting, as the engine's complaint names it: by the option, which means nothing
/// to the person, where the machine's page has a name for it.
struct RefusedSetting: Equatable {
    let message: String
    /// The part of the machine's page where it is changed.
    let tab: MachineTab

    /// The words `refuse` in notvm-cli's `usage.rs` ends an option it does not take with, as `Library.reason` gives them.
    static let ending = " is not an option, or what follows it is not something it takes."

    /// What `why`, the reason `machine` stopped with, says of one of its settings. Nil for anything else, which keeps the
    /// engine's words.
    static func of(_ why: String?, in machine: Machine) -> RefusedSetting? {
        guard let why, machine.system != .macos else { return nil }
        let option: String
        if why.hasSuffix(ending) {
            option = String(why.dropLast(ending.count))
        } else if why == "--monitors needs a number from 1 to 4." {
            option = "--monitors"
        } else if why.hasPrefix("--cpus takes ") {
            option = "--cpus"
        } else if why.hasPrefix("--mem is in MiB") {
            option = "--mem"
        } else {
            return nil
        }
        // What the person typed goes last on the command line, and so is what was refused.
        if machine.advanced.options.split(separator: " ").contains(Substring(option)) {
            return RefusedSetting(
                message: String(localized: "More options: “\(option)”, or what follows it, is not something this machine can start with."),
                tab: .advanced)
        }
        func refused(_ name: String, _ value: String?, _ tab: MachineTab) -> RefusedSetting {
            RefusedSetting(
                message: value.map { String(localized: "\(name): \($0) is not something this machine can start with.") }
                    ?? String(localized: "\(name): what is chosen is not something this machine can start with."),
                tab: tab)
        }
        switch option {
        case "--screen":
            let size = "\(machine.width) × \(machine.height)"
            return RefusedSetting(
                message: String(localized: "Resolution: \(size) is not a size this machine can start with."), tab: .display)
        case "--monitors":
            return refused(String(localized: "Monitors"), "\(machine.monitorCount)", .display)
        case "--cpus":
            return refused(String(localized: "Processor cores"), "\(machine.cpus)", .hardware)
        case "--mem":
            return refused(String(localized: "Memory"), String(localized: "\(machine.memoryGB) GB"), .hardware)
        case "--cores":
            return refused(String(localized: "Which of the Mac’s cores to use"), machine.cores?.label, .hardware)
        case "--nic":
            return refused(String(localized: "Network"), machine.hardware.network.rawValue, .hardware)
        case "--pointer":
            return machine.touchpad == true
                ? refused(String(localized: "Trackpad as a touchpad"), nil, .input)
                : refused(String(localized: "Capture the mouse"), nil, .input)
        case "--gamepad-kind":
            return refused(String(localized: "Game controller"), nil, .input)
        case "--net-down":
            return refused(String(localized: "Download limit"), machine.downloadLimit.map { "\($0) Mbit/s" }, .network)
        case "--net-up":
            return refused(String(localized: "Upload limit"), machine.uploadLimit.map { "\($0) Mbit/s" }, .network)
        case "--forward":
            return refused(String(localized: "Port forwarding"), machine.advanced.forward, .advanced)
        case "--mac":
            return refused(String(localized: "MAC address"), machine.advanced.mac, .advanced)
        case "--usb":
            return refused(String(localized: "USB device"), machine.advanced.usbDevice, .advanced)
        default:
            return nil
        }
    }

    /// The button that opens the page it is on.
    var button: String {
        switch tab {
        case .display: String(localized: "Open Display Settings")
        case .hardware: String(localized: "Open Hardware Settings")
        case .input: String(localized: "Open Input Settings")
        case .network: String(localized: "Open Network Settings")
        default: String(localized: "Open Advanced Settings")
        }
    }
}

extension Library {
    /// Go to where the setting is changed.
    func showSetting(_ setting: RefusedSetting, of id: UUID) {
        MachineTab.show(setting.tab, for: id)
        closePreview()
        page = .machine(id)
    }
}
