import AppKit
import SwiftUI

/// The ports of this Mac that lead into a machine, and the command that gets in over ssh. A running machine is asked
/// which it has open, those it was asked for since it started included; one that is off shows what it will open.
struct PortsRow: View {
    @Environment(Library.self) private var library
    let machine: Machine
    let running: Bool
    @State private var live: [(host: Int, guest: Int)]?

    private var ports: [(host: Int, guest: Int)] {
        running ? (live ?? []) : Machine.forwards(in: machine.advanced.forward)
    }

    /// The port to ssh to: the machine's own, as it runs.
    private var sshPort: Int? { ports.first { $0.guest == 22 }?.host }

    var body: some View {
        LabeledContent("Ports") {
            VStack(alignment: .trailing, spacing: 4) {
                if ports.isEmpty {
                    Text("None forwarded").foregroundStyle(.secondary)
                }
                ForEach(Array(ports.enumerated()), id: \.offset) { _, pair in
                    Text("127.0.0.1:\(String(pair.host)) → \(String(pair.guest))").textSelection(.enabled)
                }
                if let command = machine.sshCommand(port: sshPort) {
                    Button("Copy ssh Command") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(command, forType: .string)
                    }
                    .buttonStyle(.link)
                    .help(command)
                }
            }
        }
        .task(id: running) { await refresh() }
        .onChange(of: library.statuses[machine.id]?.pid) { Task { await refresh() } }
    }

    private func refresh() async {
        guard running else { live = nil; return }
        let disk = machine.disk
        let answer = await Task.detached { Control.ask(disk, "ports", within: 1000) }.value
        live = answer.flatMap { Control.ports(in: $0) }
    }
}
