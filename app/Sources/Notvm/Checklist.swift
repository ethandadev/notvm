import SwiftUI

/// The first things to do with a new machine, each ticked from what the app can see of it: the size of its disk, its
/// forwarded ports and its snapshots. Nothing is asked of the machine itself.
struct Checklist: Equatable {
    enum Step: String, CaseIterable, Identifiable {
        case install, ssh, snapshot
        var id: String { rawValue }

        var title: LocalizedStringKey {
            switch self {
            case .install: "Install the system"
            case .ssh: "Set up SSH"
            case .snapshot: "Take a first snapshot"
            }
        }

        var hint: LocalizedStringKey {
            switch self {
            case .install: "Start the machine and follow its installer. This ticks once its disk holds a system."
            case .ssh: "Optional. Forwards a port of this Mac to the machine, so that you can sign in from Terminal."
            case .snapshot: "A point to go back to if something goes wrong. Needs the machine shut down."
            }
        }
    }

    struct Item: Equatable, Identifiable {
        let step: Step
        let done: Bool
        var id: Step { step }
    }

    /// A disk this big has had a system put on it: an empty one takes next to nothing on the Mac.
    static let installedFrom: Int64 = 2 << 30

    /// Alpine and OpenBSD are whole systems in far less, and are told apart by what their installers are called. Only
    /// while the machine is off: an installer at work may stand at that size for a while.
    static let smallSystems: [(installer: String, installedFrom: Int64)] =
        [("Alpine", 150 << 20), ("OpenBSD", 500 << 20)]

    static func installed(_ machine: Machine, diskUsed: Int64?, running: Bool) -> Bool {
        let used = diskUsed ?? 0
        if used >= installedFrom { return true }
        guard !running, let from = smallSystem(machine.installer) else { return false }
        return used >= from
    }

    /// What the system on the installer at `path` is installed from, where it is one of the small ones.
    static func smallSystem(_ path: String?) -> Int64? {
        guard let file = path.map({ URL(fileURLWithPath: $0).lastPathComponent }) else { return nil }
        return smallSystems.first { small in
            let pattern = Installer.all.first { $0.name.hasPrefix(small.installer) }?.pattern
            return pattern.map { file.wholeMatch(of: try! Regex($0)) != nil } == true
        }?.installedFrom
    }

    private static func key(_ id: UUID) -> String { "checklistInstalled.\(id.uuidString)" }

    /// That the machine was once seen to hold a system. It stays so when the installer is ejected.
    static func recorded(_ id: UUID, in store: UserDefaults = .standard) -> Bool { store.bool(forKey: key(id)) }
    static func record(_ id: UUID, in store: UserDefaults = .standard) { store.set(true, forKey: key(id)) }

    let items: [Item]

    /// The steps that apply to `machine`. A Mac machine has no snapshots and no SSH forwarding, and a template is never
    /// started, so those have no list.
    init(machine: Machine, diskUsed: Int64?, snapshotCount: Int, running: Bool = false, recorded: Bool = false) {
        guard machine.hasControls, machine.template != true else {
            items = []
            return
        }
        let installed = recorded || Self.installed(machine, diskUsed: diskUsed, running: running)
        var found = [Item(step: .install, done: installed)]
        if machine.canForwardPorts { found.append(Item(step: .ssh, done: machine.sshPort != nil)) }
        found.append(Item(step: .snapshot, done: snapshotCount > 0))
        items = found
    }

    /// The steps that have to be done for the list to be finished. SSH is offered, and no more.
    private var needed: [Item] { items.filter { $0.step != .ssh } }
    var finished: Bool { needed.allSatisfy(\.done) }
    /// What the list says it has, which is every step it shows: with SSH left out, two ticks of three read as one of two.
    var done: Int { items.filter(\.done).count }
    var count: Int { items.count }
}

extension Library {
    /// Whether an installer may be in the middle of its work on the machine's disk: while it runs, while it is
    /// suspended, and while anything holds the disk, as a machine does that has not been heard from yet.
    func installerMayBeAtWork(_ machine: Machine) -> Bool {
        running.contains(machine.id) || isSuspended(machine) || Self.inUse(machine.disk)
    }
}

/// The checklist as a section of the page, until it is done or hidden.
struct ChecklistSection: View {
    @Environment(Library.self) private var library
    let machine: Machine
    /// Takes the person to the part of the page that does a step.
    let open: (Checklist.Step) -> Void
    @AppStorage private var hidden: Bool
    @State private var used: Int64?
    /// Whether something was still at work on the disk when it was last measured.
    @State private var atWork = false
    @State private var offeringSSH = false

    init(machine: Machine, open: @escaping (Checklist.Step) -> Void) {
        self.machine = machine
        self.open = open
        _hidden = AppStorage(wrappedValue: false, "checklistHidden.\(machine.id.uuidString)")
    }

    var body: some View {
        let list = Checklist(
            machine: machine, diskUsed: used, snapshotCount: library.snapshots[machine.id]?.count ?? 0,
            running: atWork || library.running.contains(machine.id), recorded: Checklist.recorded(machine.id))
        Group {
            if !hidden, !list.items.isEmpty, !list.finished {
                Section {
                    ForEach(list.items) { item in row(item) }
                    HStack {
                        Text("\(list.done) of \(list.count) done").foregroundStyle(.secondary)
                        Spacer()
                        Button {
                            hidden = true
                        } label: {
                            Text("Hide Checklist").frame(minHeight: 20).contentShape(.rect)
                        }
                            .buttonStyle(.link)
                            .help("Hides it for this machine. It also goes by itself once every step is done.")
                    }
                    .font(.caption)
                } header: {
                    Text("Getting started")
                }
            }
        }
        .task(id: machine.disk) { measure() }
        .task(id: library.running.contains(machine.id)) {
            measure()
            await library.loadSnapshots(machine)
        }
        .setUpSSH(machine, offering: $offeringSSH)
    }

    private func measure() {
        used = DiskSpace(machine.disk)?.used
        atWork = library.installerMayBeAtWork(machine)
        if Checklist.installed(machine, diskUsed: used, running: atWork) {
            Checklist.record(machine.id)
        }
    }

    private func row(_ item: Checklist.Item) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: item.done ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(item.done ? Color.green : Color.secondary)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.step.title).strikethrough(item.done, color: .secondary)
                    if !item.done {
                        Text(item.step.hint).font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            .accessibilityElement(children: .combine)
            .accessibilityValue(item.done ? Text("Done") : Text("Not done"))
            Spacer(minLength: 0)
            if !item.done { button(item.step) }
        }
    }

    @ViewBuilder private func button(_ step: Checklist.Step) -> some View {
        switch step {
        case .install:
            if !library.running.contains(machine.id) {
                Button(library.isSuspended(machine) ? "Resume" : "Start") { library.start(machine) }
                    .disabled(library.busy.contains(machine.id))
            }
        case .ssh:
            Button("Set Up SSH…") { offeringSSH = true }
        case .snapshot:
            Button("Open Snapshots") { open(.snapshot) }
        }
    }
}

/// Things worth a look on a machine's page, from what the app already knows. Each can be dismissed.
enum Health {
    enum Kind: String, CaseIterable, Identifiable {
        case installRoom, macDiskLow, diskFull, diskMissing, snapshotOld
        var id: String { rawValue }
    }

    struct Facts: Equatable {
        /// What the Mac's disk the machine's disk is on has free.
        var macFree: Int64?
        var diskUsed: Int64?
        var diskSize: Int64?
        var diskExists = true
        var newestSnapshot: Date?
        var now = Date.now
        /// What a system still to be installed will take, or nil where there is none or the disk has its room already.
        var installNeed: Int64?
    }

    /// Below this much free on the Mac, a machine's disk growing could fill it.
    static let lowFree: Int64 = 10 << 30
    /// The share of its size at which a disk counts as nearly full.
    static let nearlyFull = 0.9
    static let snapshotAgeDays = 30

    static func problems(_ facts: Facts) -> [Kind] {
        var found: [Kind] = []
        if !facts.diskExists { return [.diskMissing] }
        // What installing needs says more than that room is low, so only one of the two is said.
        if let free = facts.macFree, let need = facts.installNeed, free < need {
            found.append(.installRoom)
        } else if let free = facts.macFree, free < lowFree {
            found.append(.macDiskLow)
        }
        if let used = facts.diskUsed, let size = facts.diskSize, size > 0, Double(used) / Double(size) >= nearlyFull {
            found.append(.diskFull)
        }
        if let newest = facts.newestSnapshot,
           facts.now.timeIntervalSince(newest) > Double(snapshotAgeDays) * 86_400 {
            found.append(.snapshotOld)
        }
        return found
    }

    /// About what an installed system takes of this Mac's disk, going by the desktop ones.
    static func installNeed(_ system: Machine.System, installer: String? = nil) -> Int64? {
        if Checklist.smallSystem(installer) != nil { return nil }
        return switch system {
        case .windows: 25_000_000_000
        case .linux: 8_000_000_000
        case .macos, .custom: nil
        }
    }

    /// What a banner's own button does about it.
    struct Fix: Equatable {
        let title: String
        /// Why it cannot be done as the machine is now, which the button's help says. Nil when it can.
        var refused: String?
    }

    /// The button of a banner, where there is something to do from here. Nothing here ever turns a machine off.
    static func fix(_ kind: Kind, running: Bool, suspended: Bool, busy: Bool) -> Fix? {
        let title: String
        switch kind {
        case .diskFull: title = String(localized: "Make Bigger…")
        case .snapshotOld: title = String(localized: "Take Snapshot")
        case .installRoom, .macDiskLow, .diskMissing: return nil
        }
        let refused: String? = if running {
            String(localized: "Shut the machine down first.")
        } else if busy {
            String(localized: "Wait until the machine’s disk is free.")
        } else if suspended, kind == .diskFull {
            String(localized: "Resume the machine and shut it down first, or discard its saved state.")
        } else {
            nil
        }
        return Fix(title: title, refused: refused)
    }

    /// The days since `date`, as the banner says it.
    static func days(since date: Date, now: Date) -> Int {
        max(0, Int(now.timeIntervalSince(date) / 86_400))
    }

    // MARK: Dismissing

    private static func key(_ id: UUID) -> String { "healthDismissed.\(id.uuidString)" }

    static func dismissed(_ id: UUID) -> Set<String> {
        Set(UserDefaults.standard.stringArray(forKey: key(id)) ?? [])
    }

    static func dismiss(_ kind: Kind, of id: UUID) {
        UserDefaults.standard.set(Array(dismissed(id).union([kind.rawValue])).sorted(), forKey: key(id))
    }

    /// What the Mac's disk under `path` has free, counting what it could free up itself.
    static func macFree(at path: String) -> Int64? {
        let values = try? URL(fileURLWithPath: path).resourceValues(
            forKeys: [.volumeAvailableCapacityForImportantUsageKey, .volumeAvailableCapacityKey])
        return macFree(important: values?.volumeAvailableCapacityForImportantUsage,
                       plain: values?.volumeAvailableCapacity)
    }

    /// The first counts what the Mac could free up itself, and is 0 for any volume but the startup one.
    static func macFree(important: Int64?, plain: Int?) -> Int64? {
        [important, plain.map(Int64.init)].compactMap { $0 }.max()
    }

    /// The last time a snapshot of the disk was made, from its files.
    static func newestSnapshot(of disk: String, named names: [String]) -> Date? {
        let folder = URL(fileURLWithPath: disk + ".snapshots")
        return names.compactMap { name in
            if let parsed = AutoSnapshots.parse(name) { return parsed.date }
            return try? folder.appendingPathComponent(name).resourceValues(forKeys: [.contentModificationDateKey])
                .contentModificationDate
        }.max()
    }
}

/// Small banners at the top of the page, one for each thing the app noticed that has not been dismissed.
struct HealthStrip: View {
    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var still
    let machine: Machine
    /// Take the page to where the disk is made bigger.
    var makeBigger: () -> Void = {}
    /// What is already known, for a picture of the app; otherwise it is measured.
    var posed: Health.Facts?
    @State private var facts = Health.Facts()
    @State private var gone: Set<String> = []

    var body: some View {
        let facts = posed ?? self.facts
        let shown = Health.problems(facts).filter { !gone.contains($0.rawValue) }
        let failure = library.scheduledFailures[machine.id]
        // Not while the restart that puts them in place is under way.
        let waiting = library.restarts[machine.id] == nil && library.changesWaiting(machine) == true
        VStack(spacing: 8) {
            if waiting {
                banner("arrow.clockwise", .secondary, Self.waitingWords, fix: restartNow)
            }
            ForEach(shown) { kind in
                banner(symbol(kind), color(kind), message(kind, facts), fix: fix(kind)) {
                    Health.dismiss(kind, of: machine.id)
                    gone.insert(kind.rawValue)
                }
            }
            if let failure {
                // Not remembered as dismissed: the next failure is news again.
                banner("exclamationmark.triangle", .orange, Self.failureWords(failure)) {
                    library.scheduledFailures[machine.id] = nil
                    Announcements.forget("failure", of: machine.id)
                }
            }
        }
        .padding(.horizontal, 20)
        // What is up now, each said the first time this run that it is. The facts come after the page does.
        .onChange(of: (waiting ? ["waiting"] : []) + shown.map(\.rawValue) + (failure == nil ? [] : ["failure"]),
                  initial: true) { _, up in
            let words = up.compactMap { kind -> String? in
                guard Announcements.firstTime(kind, of: machine.id) else { return nil }
                return switch Health.Kind(rawValue: kind) {
                case let problem?: String(localized: message(problem, facts))
                case nil where kind == "waiting": String(localized: Self.waitingWords)
                case nil: failure.map { String(localized: Self.failureWords($0)) }
                }
            }
            Announcements.say(words)
        }
        .padding(.bottom, shown.isEmpty && failure == nil && !waiting ? 0 : 8)
        .animation(.moves(still: still), value: shown)
        .animation(.moves(still: still), value: waiting)
        .animation(.moves(still: still), value: failure)
        .task(id: machine.id) { gone = Health.dismissed(machine.id) }
        // Again when the machine starts or stops, and when its disk has been made bigger, so that no banner stays up
        // saying what is no longer so.
        .task(id: Measured(running: library.running.contains(machine.id), busy: library.busy.contains(machine.id),
                           revision: library.stateRevision)) { await measure() }
        .onChange(of: library.snapshots[machine.id] ?? []) { Task { await measure() } }
    }

    private struct Measured: Equatable {
        let running, busy: Bool
        let revision: Int
    }

    private func measure() async {
        let disk = machine.disk
        let names = library.snapshots[machine.id] ?? []
        let toInstall = machine.installer != nil && !Checklist.recorded(machine.id)
        let sparse = library.volume(of: URL(fileURLWithPath: disk).deletingLastPathComponent()).sparse
        let running = library.installerMayBeAtWork(machine)
        let found = await Task.detached { () -> Health.Facts in
            let space = DiskSpace(disk)
            var facts = Health.Facts(
                macFree: Health.macFree(at: disk), diskUsed: space?.used, diskSize: space?.size,
                diskExists: FileManager.default.fileExists(atPath: disk),
                newestSnapshot: Health.newestSnapshot(of: disk, named: names))
            if toInstall, sparse, !Checklist.installed(machine, diskUsed: space?.used, running: running) {
                facts.installNeed = Health.installNeed(machine.system, installer: machine.installer)
            }
            return facts
        }.value
        if found != facts { facts = found }
    }

    private func symbol(_ kind: Health.Kind) -> String {
        kind == .snapshotOld ? "clock.arrow.circlepath" : "exclamationmark.triangle"
    }

    private func color(_ kind: Health.Kind) -> Color { kind == .snapshotOld ? .secondary : .orange }

    /// Restart, where it is offered at all.
    private var restartNow: (Health.Fix, () -> Void)? {
        // Nor while it is being saved, which ends this run of it.
        guard library.offersRestart(machine), !library.suspending.contains(machine.id) else { return nil }
        let refused: String? = if library.canRestart(machine) {
            nil
        } else if library.statuses[machine.id]?.paused == true {
            String(localized: "Resume the machine first.")
        } else {
            String(localized: "Wait until the machine’s disk is free.")
        }
        return (Health.Fix(title: String(localized: "Restart Now"), refused: refused), {
            library.restartAsked = Restart.Request(machine: machine.id)
        })
    }

    /// The button of a banner and what pressing it does.
    private func fix(_ kind: Health.Kind) -> (Health.Fix, () -> Void)? {
        guard let fix = Health.fix(kind, running: library.running.contains(machine.id),
                                   suspended: library.isSuspended(machine),
                                   busy: library.busy.contains(machine.id)) else { return nil }
        return (fix, {
            if kind == .diskFull {
                makeBigger()
            } else {
                Task { await library.takeSnapshotAnnounced(of: machine) }
            }
        })
    }

    private func banner(
        _ symbol: String, _ color: Color, _ text: LocalizedStringResource, fix: (Health.Fix, () -> Void)? = nil,
        dismiss: (() -> Void)? = nil
    ) -> some View {
        PageBanner(symbol: symbol, color: color, dismiss: dismiss) {
            // No fixed height: the split view asks the page for its height at its narrowest, where words that may not
            // be cut stand one to a line, and the page came out taller than the window.
            Text(text).font(.callout)
        } actions: {
            if let (fix, perform) = fix {
                Button(fix.title, action: perform)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .fixedSize()
                    .disabled(fix.refused != nil)
                    .help(fix.refused ?? "")
                    .accessibilityHint(fix.refused ?? "")
            }
        }
        .transition(.moving(.rise, still: still))
    }

    private static let waitingWords: LocalizedStringResource = "Changes are waiting. Restart, or shut the machine down and start it, to apply them. Suspending it undoes changes to the hardware."

    private static func failureWords(_ failure: String) -> LocalizedStringResource {
        "Scheduled snapshots are failing: \(failure)"
    }

    private func message(_ kind: Health.Kind, _ facts: Health.Facts) -> LocalizedStringResource {
        switch kind {
        case .installRoom:
            "Installing needs about \(DiskSpace.format(facts.installNeed ?? 0)) on this Mac, which has \(DiskSpace.format(facts.macFree ?? 0)) free. Make room before you install."
        case .macDiskLow:
            "This Mac has only \(DiskSpace.format(facts.macFree ?? 0)) free. A machine’s disk grows as it is used, so it could run out of room."
        case .diskFull:
            "The machine’s disk is almost full: \(DiskSpace.capacity(facts.diskUsed ?? 0)) of \(DiskSpace.capacity(facts.diskSize ?? 0))."
        case .diskMissing:
            "The disk file is missing. Move it back, or remove this machine."
        case .snapshotOld:
            "The last snapshot is \(Health.days(since: facts.newestSnapshot ?? .now, now: .now)) days old."
        }
    }
}
