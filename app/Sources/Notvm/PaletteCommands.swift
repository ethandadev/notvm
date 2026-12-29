import AppKit
import SwiftUI

/// One thing the command palette can do.
struct PaletteCommand: Identifiable {
    /// What it does, and to which machine when it is about one.
    let id: String
    let title: String
    let symbol: String
    /// The shortcut of the same thing in the menus, said for the machine they act on.
    var shortcut: String?
    /// The tags of the machine it is about.
    var tags: [String] = []
    /// Listed only once something is typed: the less common things, which would bury the rest.
    var queryOnly = false
    let run: @MainActor () -> Void

    /// What only a view can do: open windows.
    struct Hooks {
        var settings: @MainActor () -> Void = {}
        var window: @MainActor (String) -> Void = { _ in }
        var connections: @MainActor () -> Void = {}
    }

    /// Those of `commands` that `query` finds, best first; with nothing typed, the common ones.
    static func shown(_ commands: [PaletteCommand], for query: String) -> [PaletteCommand] {
        let listed = query.allSatisfy(\.isWhitespace) ? commands.filter { !$0.queryOnly } : commands
        return PaletteSearch.matches(query, in: listed.map(\.title), tags: listed.map(\.tags)).map { listed[$0] }
    }

    /// What can be done now: to the selected machine first, then to the machines last used, then to the app.
    @MainActor
    static func all(in library: Library, hooks: Hooks) -> [PaletteCommand] {
        let selected = library.commandTarget
        var commands = RecentMachines.order(library.machines, selected: selected?.id).flatMap { machine in
            about(machine, in: library, chosen: machine.id == selected?.id)
        }
        // Going to a machine is what the palette is most used for, so those come before the actions.
        commands = commands.filter { $0.id.hasPrefix("open ") } + commands.filter { !$0.id.hasPrefix("open ") }
        return commands + app(library, hooks: hooks)
    }

    /// What can be done to one machine as it is now. `chosen` says it is the one the menus act on.
    @MainActor
    private static func about(_ machine: Machine, in library: Library, chosen: Bool) -> [PaletteCommand] {
        var commands: [PaletteCommand] = []
        let id = machine.id
        let name = machine.name
        func add(_ verb: String, _ title: String, _ symbol: String, shortcut: String? = nil, queryOnly: Bool = false,
                 _ run: @escaping @MainActor () -> Void) {
            commands.append(PaletteCommand(id: "\(verb) \(id)", title: title, symbol: symbol,
                                           shortcut: chosen ? shortcut : nil, tags: machine.tags ?? [],
                                           queryOnly: queryOnly, run: run))
        }
        let running = library.running.contains(id)
        let busy = library.busy.contains(id)
        // Being saved, when it is not to be told anything else.
        let suspending = library.suspending.contains(id)
        if running {
            let paused = library.statuses[id]?.paused == true
            add("window", String(localized: "Show \(name)’s Window"), "macwindow", shortcut: "⇧⌘W") {
                library.showWindow(of: id)
            }
            if machine.hasControls, !suspending {
                add("pause", paused ? String(localized: "Resume \(name)") : String(localized: "Pause \(name)"),
                    paused ? "play.fill" : "pause.fill", shortcut: "⌘P") { library.togglePause(id) }
                if machine.disposable != true {
                    add("suspend", String(localized: "Suspend \(name)"), "moon.zzz", shortcut: "⌥⌘S") {
                        library.suspend(id)
                    }
                }
            }
            if !suspending {
                add("shutdown", String(localized: "Shut Down \(name)"), "power", shortcut: "⌘.") { library.shutDown(id) }
            }
            if library.canRestart(machine) {
                add("restart", String(localized: "Restart \(name)…"), "arrow.clockwise") {
                    library.restartAsked = Restart.Request(machine: id)
                }
            }
            add("stop", String(localized: "Force Stop \(name)…"), "xmark.octagon") { library.stopping = id }
            commands += keepOnTop(machine, in: library)
            if machine.hasControls {
                // What goes into the machine needs it to be going on.
                if !paused, !suspending {
                    add("immersive", String(localized: "Enter Immersive Mode for \(name)"),
                        "arrow.up.left.and.arrow.down.right") { library.enterImmersive(id) }
                    add("send", String(localized: "Send Files to \(name)…"), "arrow.down.doc") {
                        library.chooseFilesToSend(to: id)
                    }
                    commands += sendCopied(to: machine, in: library)
                    add("type", String(localized: "Type Clipboard into \(name)"), "list.clipboard", shortcut: "⇧⌘V",
                        queryOnly: true) { library.typeClipboard(into: id) }
                    add("cad", String(localized: "Send Control-Alt-Delete to \(name)"), "keyboard", queryOnly: true) {
                        library.sendControlAltDelete(id)
                    }
                    commands += sendKeys(to: machine, in: library)
                    for preset in ScreenPreset.presets(host: ScreenSize.ofThisMac) {
                        add("size \(preset.id)", String(localized: "Screen Size of \(name): \(preset.title)"),
                            "display", queryOnly: true) { library.resize(id, to: preset.size) }
                    }
                }
                add("screenshot", String(localized: "Copy Screenshot of \(name)"), "doc.on.doc", shortcut: "⇧⌘C") {
                    library.copyScreenshot(of: id, front: true)
                }
                commands += timedScreenshot(of: machine, in: library)
                commands += screenText(of: machine, in: library)
                commands += liveScreen(of: machine, in: library)
                add("save-screenshot", String(localized: "Save Screenshot of \(name)…"), "photo.badge.arrow.down", shortcut: "⇧⌘S") {
                    library.saveScreenshot(of: id, front: true)
                }
                if let take = Recordings.shared.active[id] {
                    let title = machine.monitorCount > 1
                        ? String(localized: "Stop Recording Display \(take.display) of \(name)")
                        : String(localized: "Stop Recording \(name)")
                    add("stop-recording", title, "stop.circle") {
                        library.stopRecording(of: id)
                    }
                } else if !paused {
                    add("record", String(localized: "Record the Screen of \(name)…"), "record.circle") {
                        library.startRecording(of: id, sound: false, front: true)
                    }
                    add("record-sound", String(localized: "Record the Screen of \(name) with Sound…"), "waveform.circle",
                        queryOnly: true) { library.startRecording(of: id, sound: true, front: true) }
                }
            }
            if library.canEjectSticks(id) {
                add("eject", String(localized: "Eject USB Sticks of \(name)"), "eject") {
                    Task { await library.ejectSticks(id) }
                }
            }
            if machine.sshCommand() != nil {
                add("open-ssh", String(localized: "Open ssh to \(name) in Terminal"), "terminal") {
                    library.openSSH(of: machine)
                }
            }
        } else if !busy {
            let duplicate: @MainActor () -> Void = {
                Task { await library.duplicateAnnounced(machine) }
            }
            // A template is not started: machines are made from it.
            if machine.template == true {
                add("from-template", String(localized: "New Machine from \(name)"), "plus.square.on.square", duplicate)
            } else {
                add("start", library.isSuspended(machine) ? String(localized: "Resume \(name)")
                    : String(localized: "Start \(name)"), "play.fill", shortcut: "⌘R") { library.start(machine) }
                add("duplicate", String(localized: "Duplicate \(name)"), "plus.square.on.square", shortcut: "⌘D", duplicate)
                if machine.hasControls {
                    add("snapshot", String(localized: "Take Snapshot of \(name)"), "camera", shortcut: "⌘S") {
                        Task { await library.takeSnapshotAnnounced(of: machine) }
                    }
                    add("restore", String(localized: "Restore Last Snapshot of \(name)…"), "clock.arrow.circlepath") {
                        Task { await library.restoreLastSnapshot(of: machine) }
                    }
                }
            }
            commands += safeStart(of: machine, in: library)
            add("export", String(localized: "Export \(name)…"), "square.and.arrow.up", shortcut: "⌘E") {
                library.exportWithPanel(machine)
            }
        }
        add("pin", machine.pinned == true ? String(localized: "Unpin \(name)") : String(localized: "Pin \(name)"),
            machine.pinned == true ? "pin.slash" : "pin") { library.togglePinned(id) }
        commands += copyingSettings(machine, in: library)
        add("rename", String(localized: "Rename \(name)"), "pencil", shortcut: "F2") {
            // The name is typed in the sidebar's row, which a search may have left out.
            library.machineQuery = ""
            library.keyboardWasAt = nil
            library.closePreview()
            library.page = .machine(id)
            SidebarState.shared.renaming = id
        }
        add("disk", String(localized: "Show \(name)’s Disk in Finder"), "folder", shortcut: "⇧⌘R") {
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: machine.disk)])
        }
        if machine.sshCommand() != nil {
            add("ssh", String(localized: "Copy ssh Command for \(name)"), "doc.on.clipboard") { library.copySSHCommand(of: machine) }
        }
        let tabs = MachineTab.tabs(for: machine)
        func show(_ tab: MachineTab) {
            MachineTab.show(tab, for: id)
            library.closePreview()
            library.page = .machine(id)
        }
        if tabs.contains(.snapshots) {
            add("snapshots", String(localized: "Snapshots of \(name)"), "clock") { show(.snapshots) }
        }
        add("console", String(localized: "Console of \(name)"), "text.alignleft", queryOnly: true) { show(.console) }
        if library.floating == id {
            add("float", String(localized: "Close Small Window"), "pip.exit") { library.closeFloating() }
        } else if library.canFloat(machine) {
            add("float", String(localized: "Float \(name) in a Small Window"), "pip.enter") { library.float(id) }
        }
        add("look", String(localized: "Quick Look \(name)"), "eye", shortcut: "⌘Y", queryOnly: true) { library.preview(id) }
        add("open", String(localized: "Go to \(name)"), Notvm.symbol(machine.system)) {
            library.closePreview()
            library.page = .machine(id)
        }
        return commands
    }

    /// What is about the app rather than one machine.
    @MainActor
    private static func app(_ library: Library, hooks: Hooks) -> [PaletteCommand] {
        var commands: [PaletteCommand] = []
        func add(_ verb: String, _ title: String, _ symbol: String, _ shortcut: String? = nil, queryOnly: Bool = false,
                 _ run: @escaping @MainActor () -> Void) {
            commands.append(PaletteCommand(id: verb, title: title, symbol: symbol, shortcut: shortcut,
                                           queryOnly: queryOnly, run: run))
        }
        if library.running.count > 1 {
            add("suspend-all", String(localized: "Suspend All"), "moon.stars") { Task { await library.suspendAll() } }
            commands += pauseAll(in: library)
            add("shutdown-all", String(localized: "Shut Down All"), "poweroff") { library.shutDownAll() }
        }
        commands += startPinned(in: library)
        add("new", String(localized: "New Machine…"), "plus", "⌘N") { library.creating = true }
        add("add", String(localized: "Use an Existing Disk…"), "externaldrive.badge.plus", "⌘O") { library.adding = true }
        add("all", String(localized: "All Machines"), "square.grid.2x2") { library.page = .overview }
        add("installers", String(localized: "Get an Installer"), "arrow.down.circle") { library.page = .installers }
        add("wifi", String(localized: "Wi-Fi"), "wifi") { hooks.connections() }
        add("bluetooth", String(localized: "Bluetooth"), "dot.radiowaves.left.and.right") { hooks.connections() }
        add("settings", String(localized: "Settings…"), "gearshape", "⌘,") { hooks.settings() }
        add("welcome", String(localized: "Welcome to notvm"), "hand.wave") { library.welcoming = true }
        add("shortcuts", String(localized: "Keyboard Shortcuts"), "command") { hooks.window("shortcuts") }
        add("documentation", String(localized: "Documentation"), "book", "⌘?", queryOnly: true) {
            Support.open(Support.documentation)
        }
        add("updates", String(localized: "Check for Updates…"), "arrow.triangle.2.circlepath", queryOnly: true) {
            hooks.window(Updater.windowID)
            Updater.shared.check(userInitiated: true)
        }
        add("report", String(localized: "Report a Bug…"), "ladybug") { library.reporting = ReportRequest(mode: .bug) }
        add("logs", String(localized: "Show Logs Folder"), "doc.text.magnifyingglass") { Support.showLogs() }
        return commands
    }
}
