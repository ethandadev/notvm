import SwiftUI

/// The question asked once, on the page of a machine that was shut down after its installer had been at work: whether
/// the installer can now be put away. A clean end is no proof that the installation is done, so it only asks.
enum InstallBanner {
    /// How far a machine's question has got, as kept in the settings.
    enum State: Int {
        case none, due, shown, answered
    }

    static func key(_ id: UUID) -> String { "installAsk.\(id.uuidString)" }

    /// Whether this end of a run is one to ask after. `installed` is that the disk has been seen to hold a system.
    static func follows(_ machine: Machine, status: Int32, cut: Bool, suspended: Bool, installed: Bool) -> Bool {
        status == 0 && !cut && !suspended && installed && machine.installer != nil && machine.hasControls
            && machine.template != true && machine.disposable != true
    }

    /// What it suggests, which no longer asks for a snapshot once there is one.
    static func advice(snapshots: Bool) -> String {
        snapshots ? String(localized: "If it has, eject the installer.")
            : String(localized: "Take a first snapshot, then eject the installer.")
    }

    /// Whether the page shows it: only while the machine is off, and with the installer still in.
    static func shows(_ state: State, _ machine: Machine, off: Bool) -> Bool {
        (state == .due || state == .shown) && off && machine.installer != nil
    }
}

extension Library {
    /// Note, as a machine's run ends, that its page has the question to ask. It is asked once for each machine.
    func noteInstall(_ machine: Machine, status: Int32, cut: Bool, in store: UserDefaults = .standard) {
        let installed = Checklist.installed(machine, diskUsed: DiskSpace(machine.disk)?.used, running: false)
            || Checklist.recorded(machine.id, in: store)
        // Asked of the file itself: as a run ends the machine still counts as running, so `isSuspended` would say no.
        let suspended = machine.disposable != true
            && FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk))
        guard InstallBanner.follows(machine, status: status, cut: cut, suspended: suspended, installed: installed)
        else { return }
        Checklist.record(machine.id, in: store)
        if store.integer(forKey: InstallBanner.key(machine.id)) == InstallBanner.State.none.rawValue {
            store.set(InstallBanner.State.due.rawValue, forKey: InstallBanner.key(machine.id))
        }
    }
}

/// The question itself, styled as the other banners at the top of the page.
struct InstalledBanner: View {
    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var still
    let machine: Machine
    @AppStorage private var state: Int
    @SwiftUI.State private var bounces = 0

    init(machine: Machine) {
        self.machine = machine
        _state = AppStorage(wrappedValue: InstallBanner.State.none.rawValue, InstallBanner.key(machine.id))
    }

    var body: some View {
        let off = !library.running.contains(machine.id) && !library.isSuspended(machine)
        let shown = InstallBanner.shows(InstallBanner.State(rawValue: state) ?? .none, machine, off: off)
        VStack(spacing: 0) {
            if shown {
                banner.transition(.moving(.rise, still: still))
            }
        }
        .padding(.horizontal, 20)
        .padding(.bottom, shown ? 8 : 0)
        .animation(.moves(still: still), value: shown)
        .task(id: machine.id) { await library.loadSnapshots(machine) }
    }

    private var banner: some View {
        HStack(spacing: 12) {
            Image(systemName: "checkmark.circle.fill")
                .font(.title2)
                .foregroundStyle(.green)
                .symbolEffect(.bounce, value: bounces)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("Finished installing?").font(.headline)
                Text(InstallBanner.advice(snapshots: !(library.snapshots[machine.id] ?? []).isEmpty))
                    .font(.callout).foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 0)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { buttons }
                VStack(alignment: .trailing, spacing: 8) { buttons }
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            Button {
                state = InstallBanner.State.answered.rawValue
            } label: {
                Image(systemName: "xmark").font(.caption.weight(.semibold))
                    .frame(width: 20, height: 20)
                    .contentShape(.circle)
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .help("Dismiss")
            .accessibilityLabel("Dismiss")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(.quaternary.opacity(0.6), in: .rect(cornerRadius: Corner.panel))
        .contrastEdge(.rect(cornerRadius: Corner.panel))
        .buttonBorderShape(.capsule)
        .accessibilityElement(children: .contain)
        .onAppear {
            // The tick bounces the first time it is seen, and not on coming back to the page.
            guard state == InstallBanner.State.due.rawValue else { return }
            state = InstallBanner.State.shown.rawValue
            if !still { bounces += 1 }
            if Announcements.firstTime("installed", of: machine.id) {
                Announcements.say([String(localized: "Finished installing?"),
                                   InstallBanner.advice(snapshots: !(library.snapshots[machine.id] ?? []).isEmpty)])
            }
        }
    }

    @ViewBuilder private var buttons: some View {
        let busy = library.busy.contains(machine.id)
        if (library.snapshots[machine.id] ?? []).isEmpty {
            Button("Take Snapshot") { Task { await library.takeSnapshotAnnounced(of: machine) } }
                .disabled(busy)
        }
        Button("Eject Installer") {
            var changed = machine
            changed.installer = nil
            library.update(changed)
            state = InstallBanner.State.answered.rawValue
        }
        .disabled(busy)
    }
}
