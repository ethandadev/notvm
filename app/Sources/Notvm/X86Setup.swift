import AppKit
import Observation
import SwiftUI

/// `notvm guest x86-setup` run for the person, one for each machine. It is kept here and not in its window, so that
/// closing the window leaves a set-up going, and opening it again shows where it is.
@MainActor @Observable
final class X86Setup {
    enum Engine: String, CaseIterable, Identifiable {
        case box64, fex
        var id: String { rawValue }
        var name: String { self == .box64 ? "box64" : "FEX-Emu" }
    }

    enum Action: Equatable {
        case plan, apply, check, remove

        /// Whether it changes the machine, and so is not to be stopped partway.
        var changes: Bool { self == .apply || self == .remove }
    }

    enum Phase: Equatable {
        case idle
        case running(Action)
        case succeeded(Action)
        /// With what was said about why, if anything was.
        case failed(Action, String?)
    }

    var user = ""
    var key = ""
    var engine = Engine.box64
    var rootFS = false
    private(set) var phase = Phase.idle
    private(set) var log = ""
    @ObservationIgnored private var process: Process?

    private static var kept: [UUID: X86Setup] = [:]

    static func of(_ machine: Machine) -> X86Setup {
        if let setup = kept[machine.id] { return setup }
        let setup = X86Setup()
        setup.user = machine.sshUser ?? ""
        kept[machine.id] = setup
        return setup
    }

    /// Whether a machine is of a kind this is for: an x86 Linux program needs a Linux around it, and ssh a network.
    static func isFor(_ machine: Machine) -> Bool {
        (machine.system == .linux || machine.system == .custom) && machine.hasNetwork
    }

    var isRunning: Bool { if case .running = phase { true } else { false } }

    /// Whether the machine can fetch what setting up installs. One limited to this Mac has no internet.
    static func canSetUp(_ machine: Machine) -> Bool { machine.reach != .hostOnly }

    /// What the program is run with. The machine is named by its disk, so that it is this one that is reached and not
    /// whatever else holds a port.
    func arguments(_ action: Action, disk: String) -> [String] {
        var words = ["guest", "x86-setup", disk, "--user", user, "--engine", engine.rawValue]
        if !key.isEmpty { words += ["--identity", key] }
        if rootFS && engine == .fex && (action == .plan || action == .apply) { words.append("--rootfs") }
        switch action {
        case .plan: words.append("--plan")
        case .apply: words.append("--yes")
        case .check: words.append("--check")
        case .remove: words += ["--remove", "--yes"]
        }
        return words
    }

    /// The line of the output that says why it failed: the script's own, else the program's, else the last.
    nonisolated static func reason(in log: String) -> String? {
        let lines = log.split(whereSeparator: \.isNewline).map(String.init)
        for prefix in ["x86-setup: ", "notvm: "] {
            let found = lines.last { $0.hasPrefix(prefix) && !$0.contains("its messages are above")
                && !$0.hasPrefix("notvm: forwarded ") }
            if let found { return String(found.dropFirst(prefix.count)) }
        }
        return lines.last { !$0.hasPrefix("notvm: ") }
    }

    /// Run the program, its output going to a file that is read as it grows. A file and not a pipe: a pipe would break
    /// when the app quits, and take a set-up down with it.
    func run(_ action: Action, binary: URL, disk: String) {
        guard !isRunning else { return }
        let file = FileManager.default.temporaryDirectory
            .appendingPathComponent("notvm-x86-\(UUID().uuidString).log")
        phase = .running(action)
        log = ""
        do {
            try Data().write(to: file, options: .withoutOverwriting)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
            let output = try FileHandle(forWritingTo: file)
            let process = Process()
            process.executableURL = binary
            process.arguments = arguments(action, disk: disk)
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = output
            process.standardError = output
            try process.run()
            try? output.close()
            self.process = process
            Task { await follow(process, action, file) }
        } catch {
            phase = .failed(action, error.localizedDescription)
        }
    }

    private func follow(_ process: Process, _ action: Action, _ file: URL) async {
        while process.isRunning {
            read(file)
            try? await Task.sleep(for: .milliseconds(200))
        }
        read(file)
        try? FileManager.default.removeItem(at: file)
        self.process = nil
        let good = process.terminationReason == .exit && process.terminationStatus == 0
        phase = good ? .succeeded(action) : .failed(action, Self.reason(in: log))
    }

    /// The last of the output: apt says a great deal, and only its end is looked at.
    private func read(_ file: URL) {
        guard let handle = try? FileHandle(forReadingFrom: file) else { return }
        defer { try? handle.close() }
        let size = (try? handle.seekToEnd()) ?? 0
        try? handle.seek(toOffset: size > 65_536 ? size - 65_536 : 0)
        let text = String(decoding: (try? handle.readToEnd()) ?? Data(), as: UTF8.self)
        if text != log { log = text }
    }

    /// For pictures of the app: where it is and what was printed, with nothing run.
    func pose(_ phase: Phase, log: String = "") { (self.phase, self.log) = (phase, log) }

    /// Only what changes nothing can be stopped.
    func stop() {
        if case .running(let action) = phase, !action.changes { process?.terminate() }
    }

    /// What is said of where it is.
    var summary: String? {
        switch phase {
        case .idle: nil
        case .running(.plan): String(localized: "Looking at the machine…")
        case .running(.apply): String(localized: "Setting up. This can take a few minutes.")
        case .running(.check): String(localized: "Trying an x86-64 program…")
        case .running(.remove): String(localized: "Removing…")
        case .succeeded(.plan): String(localized: "This is what would be done. Nothing has been changed yet.")
        case .succeeded(.apply): String(localized: "Done. x86-64 programs now run in this machine.")
        case .succeeded(.check): String(localized: "It works: an x86-64 program ran in this machine.")
        case .succeeded(.remove): String(localized: "Removed.")
        case .failed(_, let why):
            why.map { String(localized: "It did not work: \($0)") } ?? String(localized: "It did not work.")
        }
    }
}

/// The window for one machine.
struct X86SetupWindow: View {
    @Environment(Library.self) private var library
    let id: UUID?

    var body: some View {
        if let machine = library.machines.first(where: { $0.id == id }), X86Setup.isFor(machine) {
            X86SetupPage(machine: machine, setup: .of(machine))
                .navigationTitle("x86-64 Programs: \(machine.name)")
        } else {
            ContentUnavailableView("This window is for a Linux machine with a network.", systemImage: "cpu")
                .frame(minWidth: 460, minHeight: 360)
        }
    }
}

struct X86SetupPage: View {
    @Environment(Library.self) private var library
    let machine: Machine
    @Bindable var setup: X86Setup
    @State private var choosingKey = false
    @State private var confirmingRemove = false

    private var running: Bool { library.running.contains(machine.id) }
    private var ready: Bool { running && Machine.isLoginName(setup.user) && !setup.isRunning }

    var body: some View {
        Form {
            Section {
                TextField("User name in the machine", text: $setup.user)
                LabeledContent("SSH key") {
                    HStack {
                        Text(setup.key.isEmpty ? String(localized: "Your usual keys")
                             : (setup.key as NSString).lastPathComponent)
                            .lineLimit(1).truncationMode(.middle)
                            .help(setup.key)
                        Button("Choose…") { choosingKey = true }.fixedSize()
                        if !setup.key.isEmpty { Button("Clear") { setup.key = "" }.fixedSize() }
                    }
                }
                Picker("Translator", selection: $setup.engine) {
                    ForEach(X86Setup.Engine.allCases) { Text(verbatim: $0.name).tag($0) }
                }
                if setup.engine == .fex {
                    Toggle("Also fetch an x86-64 file system (a download of about 500 MB)", isOn: $setup.rootFS)
                }
            } header: {
                Text("Run x86-64 Linux programs in this machine")
            } footer: {
                Text("""
                    The machine needs an SSH server, sign-in with a key and sudo without a password. box64 is in Debian 13 \
                    and recent Ubuntu; FEX-Emu is for Ubuntu only.
                    """)
                    .foregroundStyle(.secondary)
            }
            .disabled(setup.isRunning)
            Section {
                HStack {
                    Button("Show What Would Be Done") { run(.plan) }
                    Button("Set Up") { run(.apply) }.buttonStyle(.borderedProminent)
                        .disabled(!X86Setup.canSetUp(machine))
                    Spacer()
                    Button("Try It") { run(.check) }
                    Button("Remove") { confirmingRemove = true }
                }
                .disabled(!ready)
                if !running {
                    Text("Start the machine first.").foregroundStyle(.secondary)
                } else if !setup.isRunning && !Machine.isLoginName(setup.user) {
                    Text("Type your user name in the machine first.").foregroundStyle(.secondary)
                }
                if !X86Setup.canSetUp(machine) {
                    Text("Setting up needs the internet, which a machine limited to this Mac does not reach.")
                        .foregroundStyle(.secondary)
                }
            }
            if let summary = setup.summary {
                Section {
                    HStack(spacing: 8) {
                        if setup.isRunning { ProgressView().controlSize(.small) }
                        if case .failed = setup.phase {
                            WarningLabel(text: summary, failed: true)
                        } else {
                            Text(summary)
                        }
                        Spacer()
                        if case .running(let action) = setup.phase, !action.changes {
                            Button("Stop") { setup.stop() }
                        }
                    }
                    if case .running(let action) = setup.phase, action.changes {
                        Text("Closing this window leaves it going.").foregroundStyle(.secondary)
                    }
                    if !setup.log.isEmpty {
                        ScrollView {
                            Text(verbatim: setup.log)
                                .font(.system(.caption, design: .monospaced))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        // Follows what is printed, and begins at the top while there is little of it.
                        .defaultScrollAnchor(.bottom)
                        .defaultScrollAnchor(.top, for: .alignment)
                        .frame(height: 220)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .frame(minWidth: 460, minHeight: 360)
        .roundControls()
        .confirmationDialog("Remove \(setup.engine.name) from this machine?", isPresented: $confirmingRemove) {
            Button("Remove", role: .destructive) { run(.remove) }
        } message: {
            Text("x86-64 programs will no longer run in it until it is set up again.")
        }
        .fileImporter(isPresented: $choosingKey, allowedContentTypes: [.item]) {
            if case .success(let file) = $0 { setup.key = file.path }
        }
        .fileDialogBrowserOptions(.includeHiddenFiles)
        .onChange(of: setup.phase) { _, _ in
            if !setup.isRunning, let summary = setup.summary { AccessibilityNotification.Announcement(summary).post() }
        }
    }

    private func run(_ action: X86Setup.Action) {
        setup.run(action, binary: library.binary, disk: machine.disk)
    }
}
