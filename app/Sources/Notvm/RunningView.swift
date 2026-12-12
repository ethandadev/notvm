import SwiftUI

/// The picture of a machine's screen, with what it is using while it runs. Clicking it goes to the machine's window.
struct ScreenPreview: View {
    @Environment(Library.self) private var library
    let machine: Machine

    private var running: Bool { library.running.contains(machine.id) }
    private var paused: Bool { library.statuses[machine.id]?.paused == true }

    var body: some View {
        Button {
            library.showWindow(of: machine.id)
        } label: {
            screen
        }
        .buttonStyle(PressStyle())
        .allowsHitTesting(running)
        .help(running ? "Show the machine's window" : "The screen as it was last seen")
        .accessibilityLabel(running ? "Show the window of \(machine.name)" : "Last screen of \(machine.name)")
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
                Label(DiskSpace.format(Int64(usage.memory)), systemImage: "memorychip")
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
        .navigationTitle("All Machines")
    }

    private func card(_ machine: Machine) -> some View {
        let running = library.running.contains(machine.id)
        return VStack(alignment: .leading, spacing: 8) {
            ScreenPreview(machine: machine)
                .aspectRatio(16 / 10, contentMode: .fit)
            HStack {
                Button(machine.name) { library.page = .machine(machine.id) }
                    .buttonStyle(.plain)
                    .font(.headline)
                    .lineLimit(1)
                Spacer()
                if running {
                    Button("Shut down", systemImage: "power") { library.shutDown(machine.id) }
                        .labelStyle(.iconOnly)
                        .help("Shut down")
                } else {
                    Button("Start", systemImage: "play.fill") { library.start(machine) }
                        .labelStyle(.iconOnly)
                        .help("Start")
                        .disabled(library.busy.contains(machine.id))
                }
            }
            if running {
                UsageLine(machine: machine)
            } else {
                Text("\(machine.system.rawValue) · \(machine.cpus) cores · \(machine.memoryGB) GB")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(12)
        .glassEffect(.regular, in: .rect(cornerRadius: 16))
    }
}

/// The machines, from the menu bar.
struct MenuBarMenu: View {
    @Environment(Library.self) private var library
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        ForEach(library.machines) { machine in
            let running = library.running.contains(machine.id)
            let paused = library.statuses[machine.id]?.paused == true
            Menu(running ? "\(machine.name) — \(paused ? "paused" : "running")" : machine.name) {
                if running {
                    Button("Show Window") { library.showWindow(of: machine.id) }
                    Button("Enter Immersive Mode") { library.enterImmersive(machine.id) }.disabled(paused)
                    Button(paused ? "Resume" : "Pause") { library.togglePause(machine.id) }
                    Button("Suspend") { library.suspend(machine.id) }.disabled(machine.disposable == true)
                    Button("Shut Down") { library.shutDown(machine.id) }
                } else {
                    Button("Start") { library.start(machine) }.disabled(library.busy.contains(machine.id))
                }
            }
        }
        Divider()
        Button("Open notvm") {
            openWindow(id: "main")
            NSApp.activate()
        }
        SettingsLink()
        Divider()
        Button("Quit notvm") { NSApp.terminate(nil) }
    }
}
