import AppKit

/// What the Dock icon's menu offers: each machine, with what can be done to it from there, and a new one.
enum DockMenu {
    enum Action: Equatable {
        /// `resume` wakes a suspended machine, `unpause` lets a paused one go on.
        case start, resume, shutDown, showWindow, pause, unpause, suspend, restart

        static var allTitles: [String] { [start, resume, shutDown, showWindow, pause, unpause, suspend, restart].map(\.title) }

        var title: String {
            switch self {
            case .start: String(localized: "Start")
            case .resume, .unpause: String(localized: "Resume")
            case .shutDown: String(localized: "Shut Down")
            case .showWindow: String(localized: "Show Window")
            case .pause: String(localized: "Pause")
            case .suspend: String(localized: "Suspend")
            case .restart: String(localized: "Restart…")
            }
        }
    }

    struct Entry: Equatable {
        let id: UUID
        let title: String
        let state: MachineState
        /// Being saved, which the menu says in place of the state.
        var suspending = false
        let actions: [Action]
        /// The symbol and colour the person gave the machine, where they gave either.
        var symbol: String?
        var accent: String?
    }

    /// One entry for each machine that can be started or shut down, the pinned ones first as everywhere. A template is
    /// not started, so it has none, and a machine whose disk is being worked on, or that is being saved, is left alone.
    static func entries(_ machines: [Machine], state: (Machine) -> MachineState, busy: (Machine) -> Bool,
                        suspending: (Machine) -> Bool = { _ in false }) -> [Entry] {
        let ordered = machines.filter { $0.pinned == true } + machines.filter { $0.pinned != true }
        return ordered.compactMap { machine in
            let state = state(machine)
            guard machine.template != true else { return nil }
            let actions: [Action] = switch state {
            case .running, .paused:
                if suspending(machine) {
                    // It is not to be told anything while it is saved.
                    [.showWindow]
                } else if !machine.hasControls || busy(machine) {
                    [.showWindow, .shutDown]
                } else {
                    [.showWindow, state == .paused ? .unpause : .pause]
                        + (Library.canSuspend(machine) ? [.suspend] : [])
                        // A paused system would not hear its power button.
                        + (state == .running && machine.disposable != true ? [.restart] : []) + [.shutDown]
                }
            case .suspended: busy(machine) ? [] : [.resume]
            case .off, .template: busy(machine) ? [] : [.start]
            }
            let looked = machine.accentColour != nil || MachineLook.glyph(machine.glyph) != nil
            return Entry(id: machine.id, title: machine.name, state: state, suspending: suspending(machine), actions: actions,
                         symbol: looked ? machine.symbolName : nil, accent: machine.accentColour?.id)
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
            let header = NSMenuItem(title: entry.state.said(suspending: entry.suspending), action: nil, keyEquivalent: "")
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
            if let symbol = entry.symbol {
                item.image = MachineLook.menuImage(symbol: symbol, accent: MachineLook.accent(entry.accent))
            }
            menu.addItem(item)
        }
        func add(_ title: String, _ action: Selector) {
            let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
            item.target = target
            menu.addItem(item)
        }
        if entries.filter({ $0.state == .running || $0.state == .paused }).count > 1 {
            menu.addItem(.separator())
            add(String(localized: "Suspend All"), #selector(DockMenuTarget.suspendAll))
            // Those that offer to be paused or to go on: not macOS ones, nor one that is being saved.
            let pausable = entries.filter { $0.actions.contains(.pause) || $0.actions.contains(.unpause) }
            if !pausable.isEmpty {
                if pausable.allSatisfy({ $0.state == .paused }) {
                    add(String(localized: "Resume All"), #selector(DockMenuTarget.resumeAll))
                } else {
                    add(String(localized: "Pause All"), #selector(DockMenuTarget.pauseAll))
                }
            }
            add(String(localized: "Shut Down All"), #selector(DockMenuTarget.shutDownAll))
        }
        if target.library?.canStartPinned == true {
            menu.addItem(.separator())
            add(String(localized: "Start Pinned"), #selector(DockMenuTarget.startPinned))
        }
        if !entries.isEmpty { menu.addItem(.separator()) }
        add(String(localized: "New Machine…"), #selector(DockMenuTarget.newMachine))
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
        case .pause, .unpause: library.togglePause(machine.id)
        case .suspend: library.suspend(machine.id)
        case .restart:
            // The question is asked in the window of the app.
            library.restartAsked = Restart.Request(machine: machine.id)
            library.showMainWindow?()
            NSApp?.activate()
        }
    }

    @objc func startPinned() { library?.startPinned() }

    @objc func suspendAll() { Task { await library?.suspendAll() } }

    @objc func pauseAll() { Task { await library?.setAllPaused(true) } }

    @objc func resumeAll() { Task { await library?.setAllPaused(false) } }

    @objc func shutDownAll() { library?.shutDownAll() }

    @objc func newMachine() {
        guard let library else { return }
        library.showMainWindow?()
        NSApp?.activate()
        library.creating = true
    }
}
