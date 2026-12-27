import Foundation

/// What the Command key is in a Linux or Windows machine (`--command-key`): one choice for all machines.
enum CommandKey: String, CaseIterable, Identifiable {
    case meta = "super", control, alt, auto

    var id: String { rawValue }

    static let setting = "commandKey"

    var title: String {
        switch self {
        case .meta: String(localized: "Windows or Super key")
        case .control: String(localized: "Control")
        case .alt: String(localized: "Alt")
        case .auto: String(localized: "Automatic")
        }
    }

    /// What the setting says under its choice.
    var explanation: String {
        switch self {
        case .meta:
            String(localized: "Command is the Windows key in Windows and the Super key in Linux.")
        case .control:
            String(localized: "Command-C and other shortcuts work as on the Mac, and the Control key is the Windows or Super key. In a terminal, Command-C interrupts the running program.")
        case .alt:
            String(localized: "The key next to the space bar is Alt, as on a PC’s keyboard, and Option is the Windows or Super key. The right Command key is AltGr.")
        case .auto:
            String(localized: "With another key, a click or the wheel, Command is Control. Pressed and let go by itself, it is the Windows or Super key, and so is the Control key. In a terminal, Command-C interrupts the running program.")
        }
    }

    /// The saved choice. Before there was a choice there was a switch, and on meant Control.
    static func chosen(_ saved: String, switchedToControl: Bool) -> CommandKey {
        CommandKey(rawValue: saved) ?? (switchedToControl ? .control : .meta)
    }

    static func saved(in defaults: UserDefaults = .app) -> CommandKey {
        chosen(defaults.string(forKey: setting) ?? "",
               switchedToControl: defaults.bool(forKey: Immersion.commandAsControl))
    }

    /// As options of `notvm`. Control keeps the option it had.
    var options: [String] {
        switch self {
        case .meta: []
        case .control: ["--command-as-control"]
        case .alt, .auto: ["--command-key", rawValue]
        }
    }
}

extension Library {
    /// Give the choice to the machines that are running. Without a word: a machine started by an older notvm, or one
    /// with no window of notvm's own, takes it the next time it starts or not at all.
    @discardableResult
    func tellCommandKey(_ way: CommandKey) -> Task<Void, Never> {
        let disks = machines.filter { running.contains($0.id) }.map(\.disk)
        return Task {
            for disk in disks { _ = await control(disk, "command-key \(way.rawValue)", 2000) }
        }
    }
}
