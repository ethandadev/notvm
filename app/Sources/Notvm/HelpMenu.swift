import SwiftUI

/// Everything that leads to help or to a report: the About and Help menus, the item for the menus that act on a
/// machine, the buttons of the message when a machine fails, and a switch in Settings.
struct HelpCommands: Commands {
    let library: Library

    var body: some Commands {
        CommandGroup(replacing: .appInfo) {
            Button("About notvm") { Support.showAbout() }
        }
        CommandGroup(replacing: .help) { HelpMenuItems(library: library) }
    }
}

/// The Help menu's items, by themselves so that a picture of them can be drawn.
struct HelpMenuItems: View {
    let library: Library
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Button("Welcome to notvm") {
            // The welcome is a sheet on the main window, so there has to be one for it to open on.
            openWindow(id: "main")
            library.welcoming = true
        }
        Divider()
        Button("Documentation") { Support.open(Support.documentation) }
            .keyboardShortcut("?")
        Button("Keyboard Shortcuts") { openWindow(id: "shortcuts") }
        Button("Release Notes") { Support.open(Support.releases) }
        Button("notvm on GitHub") { Support.open(Support.repository) }
        Divider()
        Button("Report a Bug…") { report(.bug) }
        Button("Collect Diagnostics…") { report(.collect) }
        Button("Show Logs Folder") { Support.showLogs() }
        Button("Copy Version Information") { Support.copyVersion() }
        Button("Copy Machine Details") {
            guard let machine = library.commandTarget else { return }
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(Support.machineDetails(machine), forType: .string)
        }
        .disabled(library.commandTarget == nil)
        Divider()
        Button("Report a Security Problem") { Support.open(Support.securityPolicy) }
    }

    private func report(_ mode: ReportRequest.Mode) {
        openWindow(id: "main")
        library.reporting = ReportRequest(mode: mode)
    }
}

extension Support {
    /// What a bug report needs of a machine, with no name and no path. Not translated, as others read it.
    @MainActor static func machineDetails(_ machine: Machine,
                                          info: [String: Any]? = Bundle.main.infoDictionary) -> String {
        let lines = versionBlock(info: info).split(separator: "\n")
        // The last line begins with the Mac's model, such as "Mac15,3".
        let model = lines.last?.components(separatedBy: ", ").first ?? ""
        return """
            \(lines.first ?? "notvm")
            Mac model: \(model)
            System: \(machine.system.rawValue)
            Cores: \(machine.cpus)
            Memory: \(machine.memoryGB) GB
            """
    }
}

/// The same item for the sidebar's menu of a machine and for the Machine menu.
struct ReportMachineButton: View {
    let library: Library
    let machine: UUID?
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Button("Report a Problem with This Machine…") {
            guard let machine else { return }
            openWindow(id: "main")
            library.reporting = ReportRequest(mode: .bug, machine: machine)
        }
        .disabled(machine == nil)
    }
}

/// The buttons of the message about what went wrong, when notvm left a crash report or it was a machine that stopped
/// with an error. Any other message has only the usual OK.
@MainActor @ViewBuilder func problemActions(_ library: Library) -> some View {
    let machine = library.problemMachine, crash = library.crashReport, kept = library.problemKept
    if let resume = library.problemResume {
        Button("Use Its Earlier Settings") {
            // Once the message has gone, so that a second one can come up.
            Task { @MainActor in library.resumeAsSuspended(resume) }
        }
    }
    if let eject = library.problemEject {
        Button("Eject USB Sticks") { Task { await library.ejectSticks(eject) } }
        Button("Cancel", role: .cancel) {}
    }
    if let setting = library.problemSetting, let machine {
        Button(setting.button) {
            // Once the message has gone, which clears what it was about.
            Task { @MainActor in library.showSetting(setting, of: machine) }
        }
    }
    if let id = library.problemSafeStart, let safe = library.machines.first(where: { $0.id == id }) {
        Button("Safe Start") {
            library.discardKept(kept)
            // Once the message has gone, so that a second one can come up.
            Task { @MainActor in library.safeStart(safe) }
        }
    }
    if let machine {
        Button("Report a Bug…") {
            // Once the message has gone, so that the sheet can come up.
            Task { @MainActor in library.reporting = ReportRequest(mode: .bug, machine: machine, kept: kept) }
        }
    }
    if let log = library.offeredLog {
        Button("Open Log") { library.showLog(log, kept: kept) }
    }
    if let crash {
        Button("Show Crash Report") {
            NSWorkspace.shared.activateFileViewerSelecting([crash])
            library.discardKept(kept)
        }
    }
    if machine != nil || crash != nil {
        Button("OK", role: .cancel) { library.discardKept(kept) }
    }
}

/// The debug log's switch, at the end of the app's settings. What else helps with a fault is in the Help menu.
struct HelpSettings: View {
    @AppStorage(Settings.debugLog) private var debugLog = false

    var body: some View {
        Section {
            Toggle("Debug log for every machine", isOn: $debugLog)
        } header: {
            Text("Troubleshooting")
        } footer: {
            Text("The debug log adds what notvm does to each machine’s log, from its next start. Nothing is sent anywhere.")
        }
    }
}
