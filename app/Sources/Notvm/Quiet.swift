import Foundation

/// Tells when a running machine has gone quiet, from the processor time it uses.
/// That is what the Mac already knows of the machine's process: nothing is asked of, or installed in, the guest.
struct Quiet: Equatable {
    /// The share of the machine's cores, smoothed over about half a minute, below which it counts as idle...
    static let idleBelow = 0.05
    /// ...and above which it counts as busy.
    static let busyAbove = 0.25
    /// How long it has to have been busy for a later quiet to mean that something finished.
    static let busyFor: TimeInterval = 60
    private static let smoothing: TimeInterval = 30

    private var last: Date?
    private var load = 0.0
    private var busyTime: TimeInterval = 0
    /// Since when the load has stayed idle.
    private(set) var idleSince: Date?
    /// Whether it has been busy for `busyFor` since it last went quiet and was told of.
    private(set) var wasBusy = false

    /// One reading of the processor time, as a share of all the machine's cores (1 is every core flat out).
    mutating func add(load share: Double, now: Date) {
        let step = last.map { min(max(now.timeIntervalSince($0), 0), 60) } ?? 0
        load = last == nil ? share : load + (share - load) * min(1, step / Self.smoothing)
        last = now
        if load >= Self.busyAbove {
            busyTime += step
            if busyTime >= Self.busyFor { wasBusy = true }
            idleSince = nil
        } else if load < Self.idleBelow {
            idleSince = idleSince ?? now
        } else {
            idleSince = nil
        }
    }

    func idle(for minutes: Int, now: Date) -> Bool {
        idleSince.map { now.timeIntervalSince($0) >= Double(minutes) * 60 } ?? false
    }

    /// It was busy and has since been idle for `minutes`: what an install that finished looks like.
    func finishedWork(after minutes: Int, now: Date) -> Bool {
        wasBusy && idle(for: minutes, now: now)
    }

    /// Wait for it to be busy again before saying so a second time.
    mutating func rearm() {
        wasBusy = false
        busyTime = 0
    }
}
