import AppKit
import SwiftUI

/// What is done with the list of forwarded ports: checking one that is typed, adding it, taking one away.
enum PortList {
    struct Pair: Equatable {
        let host: Int
        let guest: Int
    }

    /// One forwarding as the page shows it.
    struct Row: Equatable, Identifiable {
        let pair: Pair
        /// Asked for in the settings, and so there again at the next start.
        let kept: Bool
        /// Open now, in a machine that runs and has said so.
        let open: Bool
        var id: String { "\(pair.host):\(pair.guest)" }
    }

    static func pairs(_ text: String) -> [Pair] {
        Machine.forwards(in: text).map { Pair(host: $0.host, guest: $0.guest) }
    }

    /// Those asked for, in their order, and then any a running machine still has open. `live` is nil when the machine
    /// is off or has not said.
    static func rows(forward: String, live: [Pair]?) -> [Row] {
        let wanted = pairs(forward)
        let asked = wanted.map { Row(pair: $0, kept: true, open: live?.contains($0) == true) }
        return asked + (live ?? []).filter { !wanted.contains($0) }.map { Row(pair: $0, kept: false, open: true) }
    }

    /// Why the two typed numbers cannot be added, or nil when they can.
    static func problem(host: String, guest: String, forward: String, live: [Pair]?) -> String? {
        func number(_ text: String) -> Int? {
            Int(text.trimmingCharacters(in: .whitespaces)).flatMap { (1...65535).contains($0) ? $0 : nil }
        }
        guard let mac = number(host), let inside = number(guest) else {
            return String(localized: "Ports are numbers from 1 to 65535.")
        }
        if pairs(forward).contains(where: { $0.host == mac }) {
            return String(localized: "Port \(String(mac)) of this Mac is already forwarded.")
        }
        // Taken away, but open until the machine starts again.
        if live?.contains(where: { $0.host == mac && $0.guest != inside }) == true {
            return String(localized: "Port \(String(mac)) of this Mac is still open until the next start.")
        }
        return nil
    }

    static func adding(_ pair: Pair, to forward: String) -> String {
        let existing = forward.trimmingCharacters(in: CharacterSet(charactersIn: ", "))
        let added = "\(pair.host):\(pair.guest)"
        return existing.isEmpty ? added : existing + ", " + added
    }

    /// Without `pair`. What else was typed there stays.
    static func removing(_ pair: Pair, from forward: String) -> String {
        forward.split(whereSeparator: { ", ".contains($0) }).map(String.init)
            .filter { pairs($0) != [pair] }.joined(separator: ", ")
    }

    /// The address of a machine port that usually serves web pages; nil for any other, as a forwarded port need not be
    /// a web server.
    static func web(_ pair: Pair) -> URL? {
        guard [80, 443, 3000, 5000, 8000, 8080, 8443, 8888].contains(pair.guest) else { return nil }
        return URL(string: "\(pair.guest == 443 || pair.guest == 8443 ? "https" : "http")://127.0.0.1:\(pair.host)")
    }
}

/// The ports of this Mac that lead into a machine, the name to sign in as, and the command that gets in over ssh. A
/// running machine is asked which ports it has open; one that is off shows what it will open.
struct PortsRow: View {
    @Environment(Library.self) private var library
    @Binding var machine: Machine
    let running: Bool
    /// A suspended machine's ports are left alone, as the rest of its settings for the run are.
    var frozen = false
    /// What a running machine has open, for a picture of the app.
    var posed: [PortList.Pair]?
    @State private var asked: [PortList.Pair]?
    @State private var adding = false

    private var live: [PortList.Pair]? { running ? (posed ?? asked) : nil }
    private var rows: [PortList.Row] { PortList.rows(forward: machine.advanced.forward, live: live) }

    /// The port to ssh to: the machine's own, as it runs.
    private var sshPort: Int? {
        rows.first { $0.pair.guest == 22 && (live == nil || $0.open) }?.pair.host
    }

    var body: some View {
        LabeledContent("Ports") {
            VStack(alignment: .trailing, spacing: 8) {
                if rows.isEmpty {
                    Text("None forwarded").foregroundStyle(.secondary)
                }
                ForEach(rows) { row($0) }
                HStack(spacing: 8) {
                    Button("Add Port…") { adding = true }
                        .disabled(frozen)
                        .help(frozen ? "Resume the machine and shut it down first, or discard its saved state."
                              : "Lead a port of this Mac to a port of the machine")
                        .popover(isPresented: $adding, arrowEdge: .bottom) {
                            AddPortForm(forward: machine.advanced.forward, live: live) { add($0) }
                        }
                    if let command = machine.sshCommand(port: sshPort) {
                        Button("Copy ssh Command") { library.copySSHCommand(of: machine, port: sshPort) }
                            .help(command)
                    }
                }
            }
        }
        .task(id: running) { await refresh() }
        .onChange(of: library.statuses[machine.id]?.pid) { Task { await refresh() } }
        TextField("SSH user", text: Binding { machine.sshUser ?? "" } set: { machine.sshUser = $0.isEmpty ? nil : $0 },
                  prompt: Text("As you sign in to the machine"))
            .help("Goes into the ssh command, so that it signs in under this name")
        if let user = machine.sshUser, !Machine.isLoginName(user) {
            Label("Left out of the ssh command: a user name has only letters, digits, dots, dashes and underscores.",
                  systemImage: "exclamationmark.triangle")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func row(_ row: PortList.Row) -> some View {
        let address = "127.0.0.1:\(row.pair.host) → \(row.pair.guest)"
        return HStack(spacing: 10) {
            if !row.kept {
                Text("Closes at the next start").font(.caption).foregroundStyle(.secondary)
            }
            if row.open, let url = PortList.web(row.pair) {
                Button("Open in Browser") { NSWorkspace.shared.open(url) }
                    .buttonStyle(.link)
                    .help(url.absoluteString)
                    .accessibilityLabel("Open port \(String(row.pair.guest)) in the browser")
            }
            Text(verbatim: address).monospacedDigit().textSelection(.enabled)
                .foregroundStyle(row.kept ? .primary : .secondary)
            if row.kept {
                Button {
                    machine.advanced.forward = PortList.removing(row.pair, from: machine.advanced.forward)
                } label: {
                    Image(systemName: "minus.circle").frame(width: 20, height: 20).contentShape(.rect)
                }
                .buttonStyle(.borderless)
                .disabled(frozen)
                .help(running ? "Takes effect at the next start." : "Stop forwarding this port")
                .accessibilityLabel("Remove the forwarding of port \(String(row.pair.host))")
                .accessibilityHint(running ? "Takes effect at the next start." : "")
            }
        }
    }

    private func add(_ pair: PortList.Pair) {
        var changed = machine
        changed.advanced.forward = PortList.adding(pair, to: machine.advanced.forward)
        machine = changed
        adding = false
        let opening = library.forwardNewPorts(of: changed)
        Task {
            await opening?.value
            await refresh()
        }
    }

    private func refresh() async {
        guard running else { asked = nil; return }
        let answer = await library.control(machine.disk, "ports", 1000)
        asked = answer.flatMap { Control.ports(in: $0) }?.map { PortList.Pair(host: $0.host, guest: $0.guest) }
    }
}

/// The two numbers of a new forwarding.
struct AddPortForm: View {
    let forward: String
    let live: [PortList.Pair]?
    let add: (PortList.Pair) -> Void
    @Environment(\.dismiss) private var dismiss
    @State var host = ""
    @State var guest = ""
    private enum Field { case host, guest }
    @FocusState private var focus: Field?

    private var problem: String? { PortList.problem(host: host, guest: guest, forward: forward, live: live) }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Add a port").font(.headline)
            Grid(alignment: .leading, horizontalSpacing: 10, verticalSpacing: 8) {
                GridRow {
                    Text("Port of this Mac")
                    TextField("Port of this Mac", text: $host, prompt: Text(verbatim: "8080"))
                        .focused($focus, equals: .host)
                }
                GridRow {
                    Text("Port in the machine")
                    TextField("Port in the machine", text: $guest, prompt: Text(verbatim: "80"))
                        .focused($focus, equals: .guest)
                }
            }
            .labelsHidden()
            .textFieldStyle(.roundedBorder)
            .onSubmit(submit)
            // Nothing is wrong with a form that is still being filled in.
            Text(host.isEmpty || guest.isEmpty ? String(localized: "Only this Mac can reach it.")
                 : problem ?? String(localized: "Only this Mac can reach it."))
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            GlassEffectContainer(spacing: 8) {
                HStack(spacing: 8) {
                    Spacer()
                    Button("Cancel", role: .cancel) { dismiss() }
                        .actionButton(.glass)
                        .keyboardShortcut(.cancelAction)
                    Button("Add", action: submit)
                        .actionButton(.prominent)
                        .keyboardShortcut(.defaultAction)
                        .disabled(problem != nil)
                }
            }
        }
        .padding(16)
        .frame(width: 300)
        .onAppear { focus = .host }
    }

    private func submit() {
        guard problem == nil, let mac = Int(host.trimmingCharacters(in: .whitespaces)),
              let inside = Int(guest.trimmingCharacters(in: .whitespaces)) else { return }
        add(PortList.Pair(host: mac, guest: inside))
    }
}
