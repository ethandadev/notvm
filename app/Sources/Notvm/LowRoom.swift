import SwiftUI

/// How little room may be left on the volume of a running machine's disk. A write that finds no room fails inside the
/// machine, which can damage its file systems, so the machine is paused while there is still some.
struct RoomLimits: Equatable {
    /// Below this the machine is paused.
    let pause: Int64
    /// Below this it is said once, and the machine goes on.
    let warn: Int64

    /// A hundredth of the volume to pause at, between 1 and 3 GB: enough for what is written before the next look and
    /// for macOS itself. A twentieth to warn at, between 5 and 15 GB: early enough to act on. A small volume, such as a
    /// memory stick, has smaller limits, a tenth and a fifth of it at the most.
    init(total: Int64?) {
        let gigabyte: Int64 = 1_000_000_000
        let size = total.flatMap { $0 > 0 ? $0 : nil } ?? 500 * gigabyte
        pause = min(max(size / 100, gigabyte), 3 * gigabyte, size / 10)
        warn = min(max(size / 20, 5 * gigabyte), 15 * gigabyte, size / 5)
    }
}

/// What has been done about the room of one running machine.
struct RoomWatch: Equatable {
    enum Hold: Equatable {
        case none
        /// Asked to pause, and not yet seen paused, for this many looks.
        case pausing(Int)
        /// Paused for want of room.
        case held
    }

    enum Step: Equatable { case nothing, warn, pause }

    private(set) var hold = Hold.none
    private(set) var warned = false
    /// The limit after the person resumed it with the room still short: half of what was free then, so that it is not
    /// paused again at once, but is once more if the room goes on running out. 0 is not at all.
    private(set) var lowered: Int64?
    /// The least a lowered limit is: under this there is nothing left to save.
    static let least: Int64 = 250_000_000

    func floor(_ limits: RoomLimits) -> Int64 { lowered ?? limits.pause }

    mutating func look(free: Int64, limits: RoomLimits, paused: Bool, canPause: Bool) -> Step {
        // Room made: what was said and allowed is forgotten.
        if free >= limits.warn + limits.warn / 4 { warned = false }
        if free >= limits.pause + limits.pause / 2 { lowered = nil }
        switch hold {
        case .held where paused:
            return .nothing
        case .held:
            // The person has resumed it.
            hold = .none
            if free < limits.pause + limits.pause / 2 {
                lowered = free / 2 >= Self.least ? min(limits.pause, free / 2) : 0
            }
        case .pausing(let looks):
            if paused { hold = .held }
            else if looks < 3 { hold = .pausing(looks + 1) }
            else { hold = .none }
            return .nothing
        case .none:
            break
        }
        if canPause && !paused && free < floor(limits) {
            hold = .pausing(0)
            warned = true
            return .pause
        }
        if free < limits.warn && !warned {
            warned = true
            return .warn
        }
        return .nothing
    }

    /// The machine has been seen paused, between two looks. Were that left to the next one, a person who resumes it
    /// before then would have it paused again.
    mutating func seenPaused() {
        if case .pausing = hold { hold = .held }
    }

    /// The machine would not pause: ask again at the next look.
    mutating func pauseFailed() { hold = .none }
}

/// The looks at the room of the running machines' volumes.
@MainActor
@Observable
final class RoomWatcher {
    struct Reading: Equatable, Sendable {
        var free: Int64
        var total: Int64?
        var volume: String

        var limits: RoomLimits { RoomLimits(total: total) }

        /// How much is free above the limit to pause at.
        var spare: Int64 { free - limits.pause }

        /// The fullest of the volumes the files are on. Room that macOS can free by itself counts as free.
        nonisolated static func of(_ files: [String]) -> Reading? {
            var fullest: Reading?
            for path in files {
                guard let free = Health.macFree(at: path) else { continue }
                let keys: Set<URLResourceKey> = [.volumeTotalCapacityKey, .volumeNameKey]
                let values = try? URL(fileURLWithPath: path).resourceValues(forKeys: keys)
                let total: Int64? = values?.volumeTotalCapacity.map { Int64($0) }
                let reading = Reading(free: free, total: total, volume: values?.volumeName ?? "")
                if fullest.map({ reading.spare < $0.spare }) ?? true { fullest = reading }
            }
            return fullest
        }
    }

    private static func usualRead() -> @Sendable ([String]) -> Reading? {
        if TestRun.isOne { return { _ in nil } }
        return { files in Reading.of(files) }
    }

    var watches: [UUID: RoomWatch] = [:]
    var readings: [UUID: Reading] = [:]
    /// The warnings the person has put away.
    var dismissed: Set<UUID> = []
    /// Reads the room; tests make it up, and no other test looks at this Mac's volumes.
    @ObservationIgnored var read: @Sendable ([String]) -> Reading? = RoomWatcher.usualRead()
    @ObservationIgnored var looking = false
    @ObservationIgnored var next = 0.0
    @ObservationIgnored var looked: Set<UUID> = []
    /// Held while room is short, so that the looks are not put off while the app is out of sight.
    @ObservationIgnored var attention: (any NSObjectProtocol)?

    /// Seconds to the next look: sooner the less there is to spare, at a rate of writing of 1.5 GB a second, between 2
    /// and 30.
    nonisolated static func wait(sparing bytes: Int64) -> Double { min(30, max(2, Double(bytes) / 1.5e9)) }

    func forget(except running: Set<UUID>) {
        for id in watches.keys where !running.contains(id) { (watches[id], readings[id]) = (nil, nil) }
        // Only when there is something to take out: each change has the banners drawn anew.
        if !dismissed.isSubset(of: running) { dismissed.formIntersection(running) }
    }

    /// Whether a look is due: the time has come, or other machines run than at the last.
    func isDue(_ running: Set<UUID>, now: Double) -> Bool { !looking && (now >= next || running != looked) }
}

extension Library {
    /// Look at the room now and then, only while machines run.
    func tickRoom(now: Double = MachineUse.uptime()) {
        room.forget(except: running)
        for id in running {
            guard let watch = room.watches[id], watch.hold != .none, let status = statuses[id] else { continue }
            if status.paused {
                if watch.hold != .held { room.watches[id]?.seenPaused() }
            } else if watch.hold == .held {
                // Resumed: it writes again, and the looks at a paused one are far apart.
                room.next = now
            }
        }
        if running.isEmpty {
            attend(false)
        } else if room.isDue(running, now: now) {
            room.looking = true
            Task { await lookAtRoom(now: now) }
        }
    }

    /// Read the room, away from the main thread, and do what it calls for.
    func lookAtRoom(now: Double = MachineUse.uptime()) async {
        room.looking = true
        defer { room.looking = false }
        let asked = machines.filter { running.contains($0.id) }.map { ($0.id, [$0.disk] + [$0.secondDisk].compactMap { $0 }) }
        let read = room.read
        let found = await Task.detached { asked.map { ($0.0, read($0.1)) } }.value
        var soonest = 30.0
        var short = false
        for (id, reading) in found {
            guard let reading, running.contains(id), let status = statuses[id],
                  let machine = machines.first(where: { $0.id == id }) else { continue }
            var watch = room.watches[id] ?? RoomWatch()
            let step = watch.look(free: reading.free, limits: reading.limits, paused: status.paused,
                                  canPause: machine.hasControls && !suspending.contains(id))
            room.readings[id] = reading
            room.watches[id] = watch
            short = short || reading.free < reading.limits.warn
            // Nothing is written while it is paused.
            soonest = min(soonest, status.paused ? 10 : RoomWatcher.wait(sparing: reading.free - watch.floor(reading.limits)))
            let free = DiskSpace.format(reading.free)
            switch step {
            case .nothing:
                break
            case .warn:
                room.dismissed.remove(id)
                sayOfRoom(machine, id: ".lowroom", machine.hasControls && watch.floor(reading.limits) > 0
                    ? String(localized: "Only \(free) is free on “\(reading.volume)”. The machine will be paused below \(DiskSpace.format(watch.floor(reading.limits))).")
                    : String(localized: "Only \(free) is free on “\(reading.volume)”."))
            case .pause:
                if await control(machine.disk, "pause", 5000) == "ok" {
                    sayOfRoom(machine, id: ".room", String(localized: "Paused: only \(free) is free on “\(reading.volume)”. Make room, or resume it."))
                    refresh()
                } else {
                    room.watches[id]?.pauseFailed()
                    soonest = 2
                }
            }
        }
        room.looked = running
        room.next = now + soonest
        attend(short)
    }

    private func sayOfRoom(_ machine: Machine, id: String, _ words: String) {
        // Not while the machine's page, which says it, is being looked at.
        let onScreen = appIsInFront() && mainWindowShown() && selected?.id == machine.id
        guard !onScreen, UserDefaults.app.object(forKey: Settings.notify) as? Bool ?? true else { return }
        notify(machine.name, words, machine.id.uuidString + id)
    }

    private func attend(_ wanted: Bool) {
        if wanted, room.attention == nil {
            room.attention = ProcessInfo.processInfo.beginActivity(
                options: .userInitiatedAllowingIdleSystemSleep, reason: "A running machine’s disk is nearly full")
        } else if !wanted, let attention = room.attention {
            ProcessInfo.processInfo.endActivity(attention)
            room.attention = nil
        }
    }
}

/// On a running machine's page: that it was paused for want of room, or that room is getting short.
struct RoomBanner: View {
    @Environment(Library.self) private var library
    @Environment(\.openWindow) private var openWindow
    let machine: Machine

    var body: some View {
        if library.running.contains(machine.id), let watch = library.room.watches[machine.id],
           let reading = library.room.readings[machine.id] {
            let free = DiskSpace.format(reading.free)
            let floor = watch.floor(reading.limits)
            if watch.hold != .none, library.statuses[machine.id]?.paused == true {
                banner {
                    Text("Paused: only \(free) is free on “\(reading.volume)”. A full disk can damage the files inside the machine. Make room, or resume it.")
                } actions: {
                    Button("Resume") { library.togglePause(machine.id) }
                }
            } else if watch.warned, reading.free < reading.limits.warn, !library.room.dismissed.contains(machine.id) {
                banner(dismiss: { library.room.dismissed.insert(machine.id) }) {
                    if machine.hasControls && floor > 0 && reading.free >= floor {
                        Text("Only \(free) is free on “\(reading.volume)”. The machine will be paused below \(DiskSpace.format(floor)).")
                    } else {
                        Text("Only \(free) is free on “\(reading.volume)”.")
                    }
                } actions: {}
            }
        }
    }

    private func banner(
        dismiss: (() -> Void)? = nil, @ViewBuilder words: () -> some View, @ViewBuilder actions: () -> some View
    ) -> some View {
        PageBanner(symbol: "externaldrive.badge.exclamationmark", color: .orange, dismiss: dismiss) {
            words().fixedSize(horizontal: false, vertical: true)
        } actions: {
            Button("Storage") { openWindow(id: "storage") }
            actions()
        }
        .padding(.horizontal, Space.page)
        .padding(.bottom, Space.small)
    }
}
