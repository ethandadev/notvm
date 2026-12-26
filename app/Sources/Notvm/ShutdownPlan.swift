import Foundation

/// When a running machine is to be shut down, as the person asked, and how far that has come.
struct ShutdownPlan: Equatable {
    enum When: Hashable {
        case minutes(Int)
        /// Once it has been busy and then quiet (`Quiet.finishedWork`).
        case finished
    }

    static let choices: [When] = [.minutes(30), .minutes(60), .minutes(120), .finished]
    /// How long the warning is up before the power button is pressed.
    static let warning: TimeInterval = 60
    /// How long it has to stay quiet to have finished, unless the machine says otherwise (`notifyWhenQuiet`).
    static let quietMinutes = 5
    /// Looks further apart than this mean that the Mac slept, and that nobody saw the warning.
    private static let slept: TimeInterval = 30

    enum Step: Equatable {
        case nothing
        /// Say that it shuts down in a minute.
        case warn
        /// Take the warning back: it is no longer about to shut down.
        case withdraw
        case shutDown
    }

    let when: When
    /// The time it shuts down at. Nil while it is not known, as the work has not finished.
    private(set) var due: Date?
    private(set) var warned = false
    private var quiet: Quiet
    private var looked: Date?
    /// When it was last seen to run again, after a pause or a sleep of the Mac, which do not count as quiet.
    private var awake: Date?

    /// `quiet` is what has been seen of the machine so far, where it is at work.
    init(_ when: When, now: Date, quiet: Quiet = Quiet()) {
        self.when = when
        self.quiet = quiet
        if case .minutes(let minutes) = when { due = now.addingTimeInterval(Double(minutes) * 60) }
        looked = now
    }

    /// One look at the machine: `load` as `Quiet.add` takes it, where one was read.
    mutating func look(load: Double?, paused: Bool, quietMinutes: Int, now: Date) -> Step {
        let gap = looked.map { now.timeIntervalSince($0) } ?? 0
        looked = now
        // A paused machine would not hear the button. It is warned of again once it runs.
        if paused {
            awake = now
            guard warned else { return .nothing }
            stand()
            return .withdraw
        }
        if when == .finished, let load { quiet.add(load: load, now: now) }
        if gap > Self.slept { awake = now }
        if !warned {
            let awakeLong = awake.map { now.timeIntervalSince($0) >= Double(quietMinutes) * 60 } ?? true
            let near = when == .finished ? awakeLong && quiet.finishedWork(after: quietMinutes, now: now)
                : due.map { now >= $0.addingTimeInterval(-Self.warning) } ?? false
            guard near else { return .nothing }
            warned = true
            due = max(due ?? now, now.addingTimeInterval(Self.warning))
            return .warn
        }
        if when == .finished, quiet.idleSince == nil {
            // It went back to work.
            stand()
            return .withdraw
        }
        if gap > Self.slept {
            due = now.addingTimeInterval(Self.warning)
            return .warn
        }
        return due.map { now >= $0 } == true ? .shutDown : .nothing
    }

    private mutating func stand() {
        warned = false
        if when == .finished { due = nil }
    }
}
