import SwiftUI

/// How long a machine has been on, kept with it in the list. Time paused, suspended or with the Mac asleep is not in it.
struct MachineUse: Codable, Equatable {
    /// Seconds on in all.
    var total = 0
    /// Seconds on in the run that began at `began`.
    var run = 0
    /// When that run's process began, in seconds since 1970.
    var began: Double?
    /// The Mac's uptime clock, which stops while it sleeps, when this was written with the machine on. Nil when it was
    /// written with it paused or off.
    var mark: Double?

    /// The Mac's uptime, without its time asleep.
    static func uptime() -> Double { Double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW)) / 1e9 }
}

/// The count for one machine while the app watches it run.
struct UseClock {
    private(set) var total: Double
    private(set) var run: Double
    /// Set anew when the machine is reset, which carries on in another process.
    var began: Double?
    private var last: Double
    private var paused: Bool
    private var unsaved = 0.0
    /// How much counted time may be lost if notvm crashes.
    static let saveEvery = 300.0

    /// Take up a machine found running. Where it is the run that was last written down, and it was on then, the time
    /// since is counted too: it ran on while notvm was not there to see. The same start time means the Mac has not
    /// restarted, so the two readings of its clock can be compared.
    init(_ kept: MachineUse?, began: Double?, now: Double, paused: Bool) {
        total = Double(kept?.total ?? 0)
        run = 0
        self.began = began
        last = now
        self.paused = paused
        guard let kept, let began, let before = kept.began, abs(before - began) < 1 else { return }
        run = Double(kept.run)
        if let mark = kept.mark, mark <= now, !paused { add(now - mark) }
    }

    /// Count up to `now`. True when what is counted is to be written down.
    mutating func tick(now: Double, paused: Bool) -> Bool {
        let changed = paused != self.paused
        if !paused && !self.paused { add(max(0, now - last)) }
        (last, self.paused) = (now, paused)
        return changed || unsaved >= Self.saveEvery
    }

    private mutating func add(_ seconds: Double) {
        total += seconds
        run += seconds
        unsaved += seconds
    }

    /// As it is to be written down, `running` or about to be let go.
    mutating func written(running: Bool) -> MachineUse {
        unsaved = 0
        return MachineUse(total: Int(total), run: Int(run), began: began, mark: running && !paused ? last : nil)
    }
}

/// The counts of the running machines.
@MainActor
@Observable
final class UseTimes {
    @ObservationIgnored var clocks: [UUID: UseClock] = [:]
    /// The process each count is of.
    @ObservationIgnored var pids: [UUID: Int32] = [:]
    /// Whole minutes, so that the views are drawn anew only as a minute passes.
    var minutes: [UUID: (run: Int, total: Int)] = [:]
    @ObservationIgnored var quitWatch: (any NSObjectProtocol)?
}

extension Library {
    /// Count the time each running machine has been on, and write it down now and then.
    func tickUse(now: Double = MachineUse.uptime()) {
        var write: [UUID: MachineUse] = [:]
        for id in running {
            guard let status = statuses[id], let machine = machines.first(where: { $0.id == id }) else { continue }
            var save = false
            var clock: UseClock
            if let counting = use.clocks[id] {
                clock = counting
                save = clock.tick(now: now, paused: status.paused)
                if use.pids[id] != status.pid {
                    // Written down, or the count would not be known for this run's after notvm is opened again.
                    clock.began = runStarted(status.pid)?.timeIntervalSince1970
                    save = true
                }
            } else {
                clock = UseClock(machine.use, began: runStarted(status.pid)?.timeIntervalSince1970, now: now,
                                 paused: status.paused)
                save = true
            }
            if save { write[id] = clock.written(running: true) }
            (use.clocks[id], use.pids[id]) = (clock, status.pid)
            let minutes = (run: Int(clock.run) / 60, total: Int(clock.total) / 60)
            if use.minutes[id].map({ $0 != minutes }) ?? true { use.minutes[id] = minutes }
        }
        for (id, var clock) in use.clocks where !running.contains(id) {
            write[id] = clock.written(running: false)
            (use.clocks[id], use.pids[id], use.minutes[id]) = (nil, nil, nil)
        }
        keep(write)
        if use.quitWatch == nil, !stillLife {
            use.quitWatch = NotificationCenter.default.addObserver(
                forName: NSApplication.willTerminateNotification, object: nil, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.writeUse() }
            }
        }
    }

    /// Write every count down, as notvm quits.
    func writeUse() {
        keep(use.clocks.keys.reduce(into: [:]) { $0[$1] = use.clocks[$1]?.written(running: true) })
    }

    private func keep(_ counted: [UUID: MachineUse]) {
        var changed = false
        for (id, counted) in counted {
            // One that has only just been started for the first time has nothing to keep yet.
            guard let index = machines.firstIndex(where: { $0.id == id }), machines[index].use != counted,
                  counted.total > 0 || machines[index].use != nil else { continue }
            machines[index].use = counted
            changed = true
        }
        if changed { save() }
    }

    /// Whole minutes the machine has been on since it was started, while it runs.
    func minutesOn(_ id: UUID) -> Int? {
        guard running.contains(id) else { return nil }
        // A machine posed for a picture has no count, only the time it was seen.
        return use.minutes[id]?.run ?? since[id].map { max(0, Int(-$0.timeIntervalSinceNow) / 60) }
    }

    /// Whole minutes it has been on in all.
    func minutesUsed(_ id: UUID) -> Int {
        use.minutes[id]?.total ?? (machines.first { $0.id == id }?.use?.total ?? 0) / 60
    }
}

/// How a length of use is said: "2 h 14 min".
enum UsedTime {
    static func words(minutes: Int) -> String {
        guard minutes > 0 else { return String(localized: "less than 1 min") }
        let (hours, rest) = (minutes / 60, minutes % 60)
        if hours == 0 { return String(localized: "\(rest) min") }
        return String(localized: "\(hours) h \(rest) min")
    }
}

/// "Used in all" on a machine's page, running or not. Nothing for one never used, or a template, which is not run.
struct UsedTimeSection: View {
    @Environment(Library.self) private var library
    let machine: Machine

    var body: some View {
        let minutes = library.minutesUsed(machine.id)
        if machine.template != true, minutes > 0 {
            Section {
                LabeledContent("Used in all", value: UsedTime.words(minutes: minutes))
                    .help("How long this machine has been on. Time paused, suspended or with the Mac asleep is not counted.")
                    .accessibilityElement(children: .combine)
            }
        }
    }
}
