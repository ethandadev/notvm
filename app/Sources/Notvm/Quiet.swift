import CoreGraphics
import Darwin
import Foundation

/// Tells when a running machine has gone quiet, from the processor time it uses and whether its window is in sight.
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

    // The window: out of sight since when, and whether it has ever been seen, which a window the app cannot find (it
    // may belong to another process) never is.
    private(set) var unseenSince: Date?
    private(set) var everSeen = false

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

    /// Whether any window of the machine can be seen on the screen now.
    mutating func add(windowVisible visible: Bool, now: Date) {
        if visible {
            everSeen = true
            unseenSince = nil
        } else if everSeen {
            unseenSince = unseenSince ?? now
        }
    }

    func idle(for minutes: Int, now: Date) -> Bool {
        idleSince.map { now.timeIntervalSince($0) >= Double(minutes) * 60 } ?? false
    }

    /// It was busy and has since been idle for `minutes`: what an install that finished looks like.
    func finishedWork(after minutes: Int, now: Date) -> Bool {
        wasBusy && idle(for: minutes, now: now)
    }

    func unseen(for minutes: Int, now: Date) -> Bool {
        unseenSince.map { now.timeIntervalSince($0) >= Double(minutes) * 60 } ?? false
    }

    /// Wait for it to be busy again before saying so a second time.
    mutating func rearm() {
        wasBusy = false
        busyTime = 0
    }
}

/// What a machine's process shows of itself on the Mac's screen.
enum WindowSight {
    /// Whether `windows` (as `CGWindowListCopyWindowInfo` gives them) hold an ordinary window of one of `owners`.
    static func hasWindow(in windows: [[String: Any]], owners: Set<Int32>) -> Bool {
        windows.contains { window in
            guard let owner = (window[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value, owners.contains(owner),
                  (window[kCGWindowLayer as String] as? NSNumber)?.intValue == 0,
                  (window[kCGWindowAlpha as String] as? NSNumber)?.doubleValue ?? 1 > 0,
                  let bounds = window[kCGWindowBounds as String] as? [String: Any],
                  (bounds["Width"] as? NSNumber)?.doubleValue ?? 0 >= 50,
                  (bounds["Height"] as? NSNumber)?.doubleValue ?? 0 >= 50 else { return false }
            return true
        }
    }

    /// `pid` and the processes it started.
    static func family(of pid: Int32) -> Set<Int32> {
        var children = [Int32](repeating: 0, count: 64)
        let bytes = proc_listchildpids(pid, &children, Int32(children.count * MemoryLayout<Int32>.size))
        let found = max(0, Int(bytes) / MemoryLayout<Int32>.size)
        return Set([pid] + children.prefix(found).filter { $0 > 1 })
    }

    /// Whether a window of the machine of process `pid` is on the screen: not closed, hidden or minimized, nor on
    /// another desktop.
    static func isOnScreen(pid: Int32) -> Bool {
        let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        return hasWindow(in: list, owners: family(of: pid))
    }
}
