import SwiftUI

/// The snapshots the app takes by itself: before something that cannot be taken back, and on a schedule. Their names
/// say when and why, so that they sort by age and are told apart from those a person made.
enum AutoSnapshots {
    enum Reason: String, CaseIterable {
        case restore, grow, scheduled
    }

    static let prefix = "auto-"
    /// How many of each kind are kept, when the person has not said.
    static let usualKept = 3
    static let mostKept = 10

    /// The names of snapshots are not words for a person: they are Gregorian and in ASCII whatever the Mac is set to,
    /// so that `notvm snapshot` takes them and they sort by age.
    static func formatter() -> DateFormatter {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.dateFormat = "yyyy-MM-dd_HH.mm.ss"
        return formatter
    }

    /// `auto-2026-12-15_10.00.00-restore`: letters, digits and dashes, as `notvm snapshot` allows.
    static func name(_ reason: Reason, at date: Date) -> String {
        "\(prefix)\(formatter().string(from: date))-\(reason.rawValue)"
    }

    /// What a name made by `name` says, if it is one.
    static func parse(_ name: String) -> (reason: Reason, date: Date)? {
        guard name.hasPrefix(prefix), let dash = name.lastIndex(of: "-"),
              let reason = Reason(rawValue: String(name[name.index(after: dash)...])) else { return nil }
        let stamp = String(name[name.index(name.startIndex, offsetBy: prefix.count)..<dash])
        guard let date = formatter().date(from: stamp) else { return nil }
        return (reason, date)
    }

    /// Those of `names` that go when only `keep` of each kind may stay, the oldest first. A snapshot that a person made,
    /// or that is not named as these are, is never among them.
    static func toPrune(_ names: [String], keep: Int) -> [String] {
        let kept = max(1, keep)
        var found: [Reason: [(name: String, date: Date)]] = [:]
        for name in names {
            if let parsed = parse(name) { found[parsed.reason, default: []].append((name, parsed.date)) }
        }
        return found.values.flatMap { snapshots in
            snapshots.sorted { ($0.date, $0.name) > ($1.date, $1.name) }.dropFirst(kept).map(\.name)
        }.sorted()
    }

    /// Those of `names` the app may delete by itself or as a lot: the ones it took, but for those a person has written a
    /// note on.
    static func own(_ names: [String], disk: String) -> [String] {
        let notes = SnapshotTree.notes(disk: disk, names: names)
        return names.filter { parse($0) != nil && notes[$0] == nil }
    }

    /// How a snapshot is called in the list: the reason and the time, for one of these.
    static func title(of name: String) -> String? {
        guard let (reason, date) = parse(name) else { return nil }
        let when = date.formatted(date: .abbreviated, time: .shortened)
        return switch reason {
        case .restore: String(localized: "Before a restore · \(when)")
        case .grow: String(localized: "Before growing the disk · \(when)")
        case .scheduled: String(localized: "Scheduled · \(when)")
        }
    }

    /// Whether the app takes a snapshot before a restore or a bigger disk. On until it is turned off.
    static var beforeRisk: Bool {
        UserDefaults.standard.object(forKey: Settings.autoSnapshots) as? Bool ?? true
    }

    /// How many of each kind of snapshot of its own the app keeps.
    static var kept: Int {
        let stored = UserDefaults.standard.integer(forKey: Settings.autoSnapshotsKept)
        return stored == 0 ? usualKept : min(max(stored, 1), mostKept)
    }
}

extension Library {
    /// The room a snapshot's file takes, which is what the disk would give back if it were deleted. Snapshots share what
    /// they have not changed with the disk and with each other on APFS, so the sum of them is more than they use.
    nonisolated static func snapshotSize(of disk: String, named name: String) -> Int64? {
        let file = URL(fileURLWithPath: disk + ".snapshots").appendingPathComponent(name)
        guard let values = try? file.resourceValues(forKeys: [.totalFileAllocatedSizeKey, .fileAllocatedSizeKey]),
              let size = values.totalFileAllocatedSize ?? values.fileAllocatedSize else { return nil }
        return Int64(size)
    }

    /// Take a snapshot of the machine's disk for `reason`, and let go of the oldest of its kind past the number kept.
    /// False if there is none to be had, in which case the problem is said and what it was for is not to go on.
    /// `keeping` is a snapshot that is about to be used, which is not let go of however old it is. With `quietly`, what
    /// goes wrong is given to it rather than put up.
    func autoSnapshot(_ machine: Machine, _ reason: AutoSnapshots.Reason, now: Date = .now,
                      keeping: String? = nil, quietly: ((String) -> Void)? = nil) async -> Bool {
        guard machine.hasControls, !stillLife else { return true }
        let name = AutoSnapshots.name(reason, at: now)
        guard await snapshotTool([machine.disk, "save", name], quietly: quietly) != nil else { return false }
        keepPicture(for: machine, with: name)
        scheduledFailures[machine.id] = nil
        // The snapshot is taken: what goes wrong from here on, quietly, is not a failure to take one.
        let quietly: ((String) -> Void)? = quietly == nil ? nil : { _ in }
        await loadSnapshots(machine, quietly: quietly)
        let own = AutoSnapshots.own(snapshots[machine.id] ?? [], disk: machine.disk)
        for old in AutoSnapshots.toPrune(own, keep: AutoSnapshots.kept) where old != keeping {
            if await snapshotTool([machine.disk, "delete", old], quietly: quietly) != nil {
                SnapshotPictures.remove(disk: machine.disk, name: old)
            }
        }
        await loadSnapshots(machine, quietly: quietly)
        return true
    }
}

/// Taking a snapshot of each machine that is off, now and then. Only of one that is off, or suspended: the disk of a
/// running machine is not at rest, and its snapshot would hold what a power cut leaves.
enum SnapshotSchedule {
    enum Interval: String, CaseIterable, Identifiable {
        case never, daily, weekly
        var id: String { rawValue }
        var seconds: TimeInterval? {
            switch self {
            case .never: nil
            case .daily: 24 * 3600
            case .weekly: 7 * 24 * 3600
            }
        }
        var title: LocalizedStringKey {
            switch self {
            case .never: "Never"
            case .daily: "Every day"
            case .weekly: "Every week"
            }
        }
    }

    /// How long after a try that did not work the next is made.
    static let retryAfter: TimeInterval = 3600
    /// How often the app looks.
    static let lookEvery: TimeInterval = 600

    static var interval: Interval {
        UserDefaults.standard.string(forKey: Settings.scheduledSnapshots).flatMap(Interval.init(rawValue:)) ?? .never
    }

    /// When the last scheduled snapshot among `names` was made.
    static func last(in names: [String]) -> Date? {
        names.compactMap { name in AutoSnapshots.parse(name).flatMap { $0.reason == .scheduled ? $0.date : nil } }.max()
    }

    /// Whether one is due: none has been made, or the interval has passed since the last.
    static func isDue(last: Date?, now: Date, interval: Interval) -> Bool {
        guard let seconds = interval.seconds else { return false }
        guard let last else { return true }
        return now.timeIntervalSince(last) >= seconds
    }

    /// Whether the machine is one to snapshot: its engine does snapshots, it is not made to forget its changes or to be
    /// used once, and nothing is running or being done to it.
    static func eligible(_ machine: Machine, running: Bool, busy: Bool) -> Bool {
        machine.hasControls && !running && !busy && machine.disposable != true && machine.throwaway != true
    }
}

/// The settings of the app's own snapshots.
struct SnapshotSettings: View {
    @AppStorage(Settings.autoSnapshots) private var before = true
    @AppStorage(Settings.autoSnapshotsKept) private var kept = 0
    @AppStorage(Settings.scheduledSnapshots) private var scheduled = SnapshotSchedule.Interval.never

    var body: some View {
        Section {
            Toggle("Take a snapshot before restoring one or making a disk bigger", isOn: $before)
            ValueStepper(title: "Keep the latest", shown: "\(AutoSnapshots.kept)",
                         value: Binding { AutoSnapshots.kept } set: { kept = $0 }, range: 1...AutoSnapshots.mostKept)
            Picker("Snapshot machines that are off", selection: $scheduled) {
                ForEach(SnapshotSchedule.Interval.allCases) { Text($0.title).tag($0) }
            }
        } header: {
            Text("Snapshots")
        } footer: {
            Text("Snapshots the app takes by itself are named for when and why. Each kind keeps the latest few. A "
                 + "machine that is running is left out of the schedule, as its disk would not be at rest.")
        }
    }
}
