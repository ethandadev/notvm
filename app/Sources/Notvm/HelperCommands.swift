import SwiftUI

/// The line that fetches the clipboard and file helper inside a machine, to copy or to have typed there.
struct HelperCommand: Equatable, Identifiable {
    /// Where it is to be run.
    let system: Machine.System
    /// Sets the helper up to start with the machine, rather than running it until its window is closed.
    let installs: Bool
    let line: String
    var id: String { line }

    /// The lines for a machine of `system`; for one that may be either, both kinds.
    static func lines(for system: Machine.System) -> [HelperCommand] {
        var found: [HelperCommand] = []
        if system != .windows {
            let fetch = "curl -s http://10.0.2.2:81/linux.sh | sh"
            found += [.init(system: .linux, installs: false, line: fetch),
                      .init(system: .linux, installs: true, line: fetch + " -s install")]
        }
        if system != .linux {
            let fetch = "irm http://10.0.2.2:81/windows.ps1 | iex"
            found += [.init(system: .windows, installs: false, line: fetch),
                      .init(system: .windows, installs: true, line: "$NotvmMode = 'install'; " + fetch)]
        }
        return found
    }

    var title: String {
        switch (system == .windows, installs) {
        case (false, false): String(localized: "Linux, in a terminal")
        case (true, false): String(localized: "Windows, in PowerShell")
        case (false, true): String(localized: "Linux, so it keeps working after a restart")
        case (true, true): String(localized: "Windows, so it keeps working after a restart")
        }
    }

    /// Why a line cannot be typed into the machine now, if it cannot.
    static func cannotType(running: Bool, paused: Bool, serves: Bool) -> String? {
        if !running { return String(localized: "Start the machine to have a line typed into it.") }
        if !serves { return String(localized: "Shut the machine down and start it again first.") }
        if paused { return String(localized: "Resume the machine to have a line typed into it.") }
        return nil
    }
}

/// The lines with their buttons. Nothing runs in the machine until Return is pressed there.
struct HelperCommands: View {
    @Environment(Library.self) private var library
    let machine: Machine

    var body: some View {
        let running = library.running.contains(machine.id)
        let why = HelperCommand.cannotType(
            running: running, paused: library.statuses[machine.id]?.paused == true,
            serves: running && library.servesHelper(machine.id))
        VStack(alignment: .leading, spacing: 8) {
            Text("Open a terminal in the machine first.")
            ForEach(HelperCommand.lines(for: machine.system)) { command in
                VStack(alignment: .leading, spacing: 3) {
                    Text(command.title)
                    Text(verbatim: command.line)
                        .font(.system(.caption, design: .monospaced))
                        .textSelection(.enabled)
                    HStack(spacing: 8) {
                        Button("Copy") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(command.line, forType: .string)
                            Notices.shared.post(String(localized: "Copied"))
                        }
                        .accessibilityHint(command.title)
                        Button("Type It into the Machine") {
                            Task { _ = await library.ask("type \(Library.typed(command.line))", of: machine.id) }
                        }
                        .disabled(why != nil)
                        .accessibilityHint(command.title)
                    }
                    .controlSize(.small)
                }
            }
            Text(why ?? String(localized: "Typing a line leaves Return for you to press."))
                .foregroundStyle(.secondary)
        }
    }
}
