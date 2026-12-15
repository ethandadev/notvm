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

    private static func formatter() -> DateFormatter {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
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
    func autoSnapshot(_ machine: Machine, _ reason: AutoSnapshots.Reason, now: Date = .now) async -> Bool {
        guard machine.hasControls, !stillLife else { return true }
        let name = AutoSnapshots.name(reason, at: now)
        guard await snapshotTool([machine.disk, "save", name]) != nil else { return false }
        await loadSnapshots(machine)
        for old in AutoSnapshots.toPrune(snapshots[machine.id] ?? [], keep: AutoSnapshots.kept) {
            _ = await snapshotTool([machine.disk, "delete", old])
        }
        await loadSnapshots(machine)
        return true
    }
}

/// The settings of the app's own snapshots.
struct SnapshotSettings: View {
    @AppStorage(Settings.autoSnapshots) private var before = true
    @AppStorage(Settings.autoSnapshotsKept) private var kept = 0

    var body: some View {
        Section {
            Toggle("Take a snapshot before restoring one or making a disk bigger", isOn: $before)
            ValueStepper(title: "Keep the latest", shown: "\(AutoSnapshots.kept)",
                         value: Binding { AutoSnapshots.kept } set: { kept = $0 }, range: 1...AutoSnapshots.mostKept)
        } header: {
            Text("Snapshots")
        } footer: {
            Text("Snapshots the app takes by itself are named for when and why. Each kind keeps the latest few.")
        }
    }
}
