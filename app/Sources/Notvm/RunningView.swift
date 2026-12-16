import SwiftUI

/// The picture of a machine's screen. While it runs, clicking it goes to the machine's window.
struct ScreenPreview: View {
    @Environment(Library.self) private var library
    let machine: Machine
    /// What a click does while the machine is off. Without it, the picture is only a picture then.
    var open: (() -> Void)?

    private var running: Bool { library.running.contains(machine.id) }
    private var paused: Bool { library.statuses[machine.id]?.paused == true }
    private var clickable: Bool { running || open != nil }

    var body: some View {
        Button {
            if running { library.showWindow(of: machine.id) } else { open?() }
        } label: {
            screen
        }
        .buttonStyle(PressStyle())
        .allowsHitTesting(clickable)
        .help(running ? "Show the machine’s window" : open != nil ? "Open \(machine.name)" : "The screen as it was last seen")
        .accessibilityLabel(running ? "Show the window of \(machine.name)"
            : open != nil ? "Open \(machine.name)" : "Last screen of \(machine.name)")
        // Not a button to VoiceOver either when a click would do nothing.
        .accessibilityRemoveTraits(clickable ? [] : .isButton)
        .accessibilityAddTraits(clickable ? [] : .isImage)
        .onAppear { library.watch(true) }
        .onDisappear { library.watch(false) }
    }

    private var screen: some View {
        ZStack {
            Color.black
            if let picture = library.pictures[machine.id] {
                Image(nsImage: picture)
                    .resizable()
                    .aspectRatio(contentMode: .fit)
                    .opacity(running && !paused ? 1 : 0.45)
                .transition(.opacity)
            } else {
                Image(systemName: symbol(machine.system))
                    .font(.system(size: 34))
                    .foregroundStyle(.white.opacity(0.35))
            }
            if paused {
                Label("Paused", systemImage: "pause.fill")
                    .font(.headline)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    .glassEffect()
            }
        }
        .aspectRatio(CGFloat(machine.width) / CGFloat(machine.height), contentMode: .fit)
        .clipShape(.rect(cornerRadius: 10))
        .animation(.flow, value: paused)
        .animation(.smooth(duration: 0.6), value: running)
    }
}

/// Processor, memory and time up, in one line.
struct UsageLine: View {
    @Environment(Library.self) private var library
    let machine: Machine

    var body: some View {
        if let usage = library.usage[machine.id] {
            HStack(spacing: 14) {
                Label("\(Int((usage.cores * 100 / Double(max(1, machine.cpus))).rounded()))% of \(machine.cpus) cores",
                      systemImage: "cpu")
                Label(DiskSpace.capacity(Int64(usage.memory)), systemImage: "memorychip")
                if let since = library.since[machine.id] {
                    Label { Text(since, style: .timer) } icon: { Image(systemName: "clock") }
                }
                Spacer()
            }
            .font(.callout.monospacedDigit())
            .foregroundStyle(.secondary)
        }
    }
}

/// Every machine at a glance.
struct OverviewView: View {
    @Environment(Library.self) private var library

    var body: some View {
        Group {
            if library.machines.isEmpty {
                NoMachines()
            } else {
                grid
            }
        }
        .navigationTitle("All Machines")
    }

    private var grid: some View {
        ScrollView {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 260, maximum: 440), spacing: 18)], spacing: 18) {
                ForEach(Array(library.machines.enumerated()), id: \.element.id) { order, machine in
                    card(machine)
                        .tilts(by: 5, lift: 1.015, corner: 16, casts: false)
                        .arrives(order)
                }
            }
            .padding(20)
        }
    }

    private func card(_ machine: Machine) -> some View {
        let running = library.running.contains(machine.id)
        let template = machine.template == true
        let suspended = library.isSuspended(machine)
        let busy = library.busy.contains(machine.id)
        return VStack(alignment: .leading, spacing: 8) {
            ScreenPreview(machine: machine) { library.page = .machine(machine.id) }
                .aspectRatio(16 / 10, contentMode: .fit)
            HStack {
                if machine.accentColour != nil || machine.glyph != nil {
                    Image(systemName: machine.symbolName)
                        .foregroundStyle(machine.accentColour?.colour ?? Color.secondary)
                        .accessibilityHidden(true)
                }
                Button(machine.name) { library.page = .machine(machine.id) }
                    .buttonStyle(.plain)
                    .font(.headline)
                    .lineLimit(1)
                Spacer()
                if running {
                    Button("Shut down \(machine.name)", systemImage: "power") { library.shutDown(machine.id) }
                        .labelStyle(.iconOnly)
                        .help("Shut down")
                } else if template {
                    Button("New machine from \(machine.name)", systemImage: "plus.square.on.square") {
                        Task { if let id = await library.duplicate(machine) { library.page = .machine(id) } }
                    }
                    .labelStyle(.iconOnly)
                    .help("New Machine from Template")
                    .disabled(busy)
                } else {
                    Button(suspended ? "Resume \(machine.name)" : "Start \(machine.name)", systemImage: "play.fill") {
                        library.start(machine)
                    }
                    .labelStyle(.iconOnly)
                    .help(suspended ? "Resume" : "Start")
                    .disabled(busy)
                }
            }
            if running, library.usage[machine.id] != nil {
                UsageLine(machine: machine)
            } else {
                summary(of: machine, running: running, template: template, suspended: suspended)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .padding(12)
        .glassEffect(.regular, in: .rect(cornerRadius: 16))
    }

    /// What a machine is, and what state it is in when that is not plain from its buttons.
    private func summary(of machine: Machine, running: Bool, template: Bool, suspended: Bool) -> Text {
        let (system, cpus, memory) = (machine.system.rawValue, machine.cpus, machine.memoryGB)
        // A macOS machine says nothing of its use, so it is only said to be running.
        if running { return Text("Running · \(system) · \(cpus) cores · \(memory) GB") }
        if template { return Text("Template · \(system) · \(cpus) cores · \(memory) GB") }
        if suspended { return Text("Suspended · \(system) · \(cpus) cores · \(memory) GB") }
        return Text("\(system) · \(cpus) cores · \(memory) GB")
    }
}

/// The machines, from the menu bar.
struct MenuBarMenu: View {
    @Environment(Library.self) private var library
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        ForEach(library.machines) { machine in
            let running = library.running.contains(machine.id)
            let paused = library.statuses[machine.id]?.paused == true
            let suspended = library.isSuspended(machine)
            let state = running ? (paused ? "paused" : "running") : suspended ? "suspended" : nil
            Menu {
                if running {
                    Button("Show Window") { library.showWindow(of: machine.id) }
                    if machine.hasControls {
                        Button("Enter Immersive Mode") { library.enterImmersive(machine.id) }.disabled(paused)
                        Button(paused ? "Resume" : "Pause") { library.togglePause(machine.id) }
                        Button("Suspend") { library.suspend(machine.id) }.disabled(machine.disposable == true)
                    }
                    if machine.sshCommand() != nil {
                        Button("Copy ssh Command") { library.copySSHCommand(of: machine) }
                        Button("Open ssh in Terminal") { library.openSSH(of: machine) }
                    }
                    Button("Shut Down") { library.shutDown(machine.id) }
                } else if machine.template == true {
                    Button("New Machine from Template") {
                        Task {
                            guard let id = await library.duplicate(machine) else { return }
                            library.page = .machine(id)
                            showMainWindow()
                        }
                    }
                    .disabled(library.busy.contains(machine.id))
                } else {
                    Button(suspended ? "Resume" : "Start") { library.start(machine) }
                        .disabled(library.busy.contains(machine.id))
                }
            } label: {
                let title = state.map { "\(machine.name) — \($0)" } ?? machine.name
                // A machine that was given a look shows it here, where a menu draws an image as it is given.
                if machine.accentColour != nil || machine.glyph != nil,
                   let image = MachineLook.menuImage(symbol: machine.symbolName, accent: machine.accentColour) {
                    Label { Text(title) } icon: { Image(nsImage: image) }
                } else {
                    Text(title)
                }
            }
        }
        Divider()
        Button("Open notvm") { showMainWindow() }
        // Not a SettingsLink, which leaves the app behind whatever else is in front.
        Button("Settings…") {
            openSettings()
            NSApp.activate()
        }
        Divider()
        Button("Quit notvm") { NSApp.terminate(nil) }
    }

    private func showMainWindow() {
        openWindow(id: "main")
        NSApp.activate()
    }
}
