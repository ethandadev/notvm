import AppKit

/// What the Dock icon's menu offers: each machine, with what can be done to it from there.
enum DockMenu {
    enum Action: Equatable {
        case start, resume, shutDown, showWindow

        static var allTitles: [String] { [start, resume, shutDown, showWindow].map(\.title) }

        var title: String {
            switch self {
            case .start: String(localized: "Start")
            case .resume: String(localized: "Resume")
            case .shutDown: String(localized: "Shut Down")
            case .showWindow: String(localized: "Show Window")
            }
        }
    }

    struct Entry: Equatable {
        let id: UUID
        let title: String
        let state: MachineState
        let actions: [Action]
    }

    /// One entry for each machine that can be started or shut down. A template is not started, so it has none, and a
    /// machine whose disk is being worked on is left alone.
    static func entries(_ machines: [Machine], state: (Machine) -> MachineState, busy: (Machine) -> Bool) -> [Entry] {
        machines.compactMap { machine in
            let state = state(machine)
            guard machine.template != true else { return nil }
            let actions: [Action] = switch state {
            case .running, .paused: [.showWindow, .shutDown]
            case .suspended: busy(machine) ? [] : [.resume]
            case .off, .template: busy(machine) ? [] : [.start]
            }
            return Entry(id: machine.id, title: machine.name, state: state, actions: actions)
        }
    }

    /// The menu itself. `perform` does an action to a machine.
    @MainActor
    static func menu(for entries: [Entry], target: DockMenuTarget) -> NSMenu {
        let menu = NSMenu()
        for entry in entries {
            let item = NSMenuItem(title: entry.title, action: nil, keyEquivalent: "")
            let submenu = NSMenu()
            submenu.autoenablesItems = false
            let header = NSMenuItem(title: entry.state.title, action: nil, keyEquivalent: "")
            header.isEnabled = false
            submenu.addItem(header)
            submenu.addItem(.separator())
            for action in entry.actions {
                let step = NSMenuItem(title: action.title, action: #selector(DockMenuTarget.perform(_:)), keyEquivalent: "")
                step.target = target
                step.representedObject = DockMenuTarget.Request(machine: entry.id, action: action)
                submenu.addItem(step)
            }
            item.submenu = submenu
            menu.addItem(item)
        }
        return menu
    }
}

/// Receives the choice made in the Dock menu and does it.
@MainActor
final class DockMenuTarget: NSObject {
    final class Request: NSObject {
        let machine: UUID
        let action: DockMenu.Action
        init(machine: UUID, action: DockMenu.Action) { (self.machine, self.action) = (machine, action) }
    }

    var library: Library?

    @objc func perform(_ sender: NSMenuItem) {
        guard let library, let request = sender.representedObject as? Request,
              let machine = library.machines.first(where: { $0.id == request.machine }) else { return }
        switch request.action {
        case .start, .resume: library.start(machine)
        case .shutDown: library.shutDown(machine.id)
        case .showWindow: library.showWindow(of: machine.id)
        }
    }
}
