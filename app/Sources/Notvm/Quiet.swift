import CoreGraphics
import Darwin
import Foundation
import IOKit
import IOKit.ps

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

    /// Whether it is at work now: the smoothed load is at `busyAbove` or over.
    var isBusy: Bool { load >= Self.busyAbove }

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
    /// Where an ordinary window is, one that Keep on Top has above the others, and one in immersive mode, which is above
    /// the menu bar.
    private static let layers = [0, Int(CGWindowLevelForKey(.floatingWindow)), Int(CGWindowLevelForKey(.statusWindow))]

    /// Whether `windows` (as `CGWindowListCopyWindowInfo` gives them) hold a machine's window of one of `owners`.
    static func hasWindow(in windows: [[String: Any]], owners: Set<Int32>) -> Bool {
        windows.contains { window in
            guard let owner = (window[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value, owners.contains(owner),
                  let layer = (window[kCGWindowLayer as String] as? NSNumber)?.intValue, layers.contains(layer),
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

/// When to suspend a running machine because of the Mac rather than the machine: nobody has used the Mac for a while,
/// or it is on its battery and the battery is low. Both are off until asked for. The Mac's own idle time and battery
/// level are all that is looked at.
struct MacSuspend: Codable, Equatable {
    /// Suspend after the Mac has had no keyboard or mouse input for this many minutes. Nil is never.
    var idleMinutes: Int?
    /// Suspend while on battery power at or below this percentage. Nil is never.
    var batteryBelow: Int?

    static let idleRange = 5...480
    static let batteryRange = 5...50
    static let usualIdle = 30
    static let usualBattery = 20
    /// A machine started or resumed on purpose is left alone this long, so that resuming it on a low battery does not
    /// suspend it again at once.
    static let grace: TimeInterval = 120

    /// Whether a suspend may be tried again, `last` being when it was last tried: one that failed is not repeated at
    /// the next look, half a minute on, which would put the same complaint up over and over.
    static func mayTry(since last: Date?, now: Date, retry: TimeInterval = Library.suspendRetry) -> Bool {
        last.map { now.timeIntervalSince($0) >= retry } ?? true
    }

    /// What the Mac is doing, as far as this looks.
    struct Mac: Equatable {
        /// Seconds since the last keyboard or mouse input.
        var idleSeconds: TimeInterval
        var onBattery: Bool
        /// The battery's charge, 0 to 100; nil for a Mac without one.
        var batteryPercent: Int?
    }

    enum Reason: Equatable { case lowBattery, idle }

    var isOn: Bool { idleMinutes != nil || batteryBelow != nil }

    /// Why the machine should be suspended now, if it should. A low battery counts first: it is the more urgent.
    /// `runningFor` is how long the machine has been running; one that just started is let be.
    func reason(for mac: Mac, runningFor: TimeInterval = .infinity) -> Reason? {
        guard runningFor >= Self.grace else { return nil }
        if let limit = batteryBelow, mac.onBattery, let level = mac.batteryPercent, level <= limit { return .lowBattery }
        if let minutes = idleMinutes, mac.idleSeconds >= Double(minutes) * 60 { return .idle }
        return nil
    }

    /// Reads the Mac as it is now: the HID system's idle time, and the power sources.
    static func readMac() -> Mac {
        let power = readPower()
        return Mac(idleSeconds: idleSeconds(), onBattery: power.onBattery, batteryPercent: power.percent)
    }

    /// Whether the Mac runs on its battery now. One without a battery counts as plugged in.
    static func onBattery() -> Bool { readPower().onBattery }

    /// What the Mac's own battery says, among the power sources.
    private static func readPower() -> (onBattery: Bool, percent: Int?) {
        var onBattery = false
        var percent: Int?
        if let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
           let list = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef] {
            for source in list {
                guard let description = IOPSGetPowerSourceDescription(info, source)?.takeUnretainedValue() as? [String: Any],
                      description[kIOPSTypeKey] as? String == kIOPSInternalBatteryType else { continue }
                onBattery = description[kIOPSPowerSourceStateKey] as? String == kIOPSBatteryPowerValue
                if let now = description[kIOPSCurrentCapacityKey] as? Int,
                   let most = description[kIOPSMaxCapacityKey] as? Int, most > 0 {
                    percent = min(100, now * 100 / most)
                }
            }
        }
        return (onBattery, percent)
    }

    /// Seconds since the last input, from the HID system (`HIDIdleTime`, in nanoseconds). Zero when it cannot be read,
    /// which counts as in use.
    static func idleSeconds() -> TimeInterval {
        let entry = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOHIDSystem"))
        guard entry != 0 else { return 0 }
        defer { IOObjectRelease(entry) }
        var properties: Unmanaged<CFMutableDictionary>?
        guard IORegistryEntryCreateCFProperties(entry, &properties, kCFAllocatorDefault, 0) == KERN_SUCCESS,
              let dictionary = properties?.takeRetainedValue() as? [String: Any],
              let nanoseconds = (dictionary["HIDIdleTime"] as? NSNumber)?.uint64Value else { return 0 }
        return TimeInterval(nanoseconds) / 1e9
    }
}

// MARK: - Suspending for the Mac's sake

/// The one look at the Mac, every half minute, that suspends machines whose rule says to.
@MainActor private var macWatch: Task<Void, Never>?

extension Library {
    /// Begin watching the Mac for the machines that ask to be suspended when it is idle or its battery is low. Safe to
    /// call again: there is only ever one watcher. It looks at nothing while no running machine has a rule.
    func startWatchingMac() {
        guard macWatch == nil else { return }
        macWatch = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(30))
                self?.suspendForMac()
            }
        }
    }

    /// Suspend each running machine whose `macSuspend` rule fits the Mac as it is now.
    func suspendForMac(_ mac: MacSuspend.Mac? = nil, now: Date = .now) {
        let ruled = machines.filter { $0.macSuspend?.isOn == true && $0.hasControls && running.contains($0.id) }
        guard !ruled.isEmpty else { return }
        let state = mac ?? MacSuspend.readMac()
        macSuspendTried = macSuspendTried.filter { running.contains($0.key) }
        for machine in ruled where !suspending.contains(machine.id) && machine.disposable != true
            && restarts[machine.id] == nil {
            let age = since[machine.id].map { now.timeIntervalSince($0) } ?? .infinity
            guard let reason = machine.macSuspend?.reason(for: state, runningFor: age),
                  MacSuspend.mayTry(since: macSuspendTried[machine.id], now: now) else { continue }
            macSuspendTried[machine.id] = now
            let why = reason == .lowBattery ? String(localized: "The Mac’s battery was low.")
                : String(localized: "The Mac was idle.")
            suspend(machine.id) { [weak self] in self?.announceSuspend(of: machine, why: why) }
        }
    }
}
