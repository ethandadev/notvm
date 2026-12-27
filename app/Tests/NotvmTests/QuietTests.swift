import Foundation
import Testing

@testable import Notvm

@Suite(.serialized) struct QuietTests {
    private let start = Date(timeIntervalSince1970: 1_800_000_000)

    /// Feed `share` once a second for `seconds`, from `at`; returns the time after.
    private func feed(_ quiet: inout Quiet, _ share: Double, seconds: Int, from at: Date) -> Date {
        for second in 1...seconds { quiet.add(load: share, now: at.addingTimeInterval(Double(second))) }
        return at.addingTimeInterval(Double(seconds))
    }

    @Test func quietAfterWorkIsToldOnceTheMinutesHavePassed() {
        var quiet = Quiet()
        var now = feed(&quiet, 0.6, seconds: 120, from: start)
        #expect(quiet.wasBusy && quiet.idleSince == nil)
        now = feed(&quiet, 0.0, seconds: 150, from: now)
        // The smoothed load takes under a minute to settle, then the five minutes count.
        #expect(!quiet.finishedWork(after: 5, now: now))
        now = feed(&quiet, 0.0, seconds: 250, from: now)
        #expect(quiet.finishedWork(after: 5, now: now))
        quiet.rearm()
        #expect(!quiet.finishedWork(after: 5, now: now))
    }

    @Test func aMachineThatWasNeverBusyHasNothingToHaveFinished() {
        var quiet = Quiet()
        let now = feed(&quiet, 0.01, seconds: 1200, from: start)
        #expect(!quiet.wasBusy)
        #expect(!quiet.finishedWork(after: 5, now: now))
        #expect(quiet.idle(for: 5, now: now))
    }

    @Test func aShortBurstIsNotWorkAndABlipDoesNotBreakTheQuiet() {
        var quiet = Quiet()
        var now = feed(&quiet, 0.9, seconds: 20, from: start)
        now = feed(&quiet, 0.0, seconds: 120, from: now)
        #expect(!quiet.wasBusy)
        // One busy second in an idle minute does not move the smoothed load out of idle.
        quiet.add(load: 0.5, now: now.addingTimeInterval(1))
        #expect(quiet.idleSince != nil)
    }

    @Test func steadyModerateUseIsNeitherBusyNorIdle() {
        var quiet = Quiet()
        let now = feed(&quiet, 0.12, seconds: 600, from: start)
        #expect(!quiet.wasBusy && quiet.idleSince == nil && !quiet.idle(for: 1, now: now))
    }

    @MainActor @Test func theLibraryTellsOnceWhenARunningMachineGoesQuiet() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("quiet-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
        let library = Library()
        library.schedulesItself = false
        library.stillLife = true
        let disk = dir.appendingPathComponent("d.img")
        try Data(count: 10).write(to: disk)
        let id = try #require(library.add(disk: disk))
        var machine = try #require(library.machines.first { $0.id == id })
        machine.cpus = 2
        machine.notifyWhenQuiet = 2
        library.update(machine)
        var told: [String] = []
        library.announceQuiet = { told.append($0.name) }
        var now = start
        library.pose(id, .init(running: true, usage: [Usage(cores: 1.6, memory: 1)]))
        for _ in 0..<120 { now += 1; library.watchQuiet(now: now) }
        library.pose(id, .init(running: true, usage: [Usage(cores: 0.0, memory: 1)]))
        for _ in 0..<400 { now += 1; library.watchQuiet(now: now) }
        #expect(told == [machine.name])
        // Not again, while it stays quiet.
        for _ in 0..<400 { now += 1; library.watchQuiet(now: now) }
        #expect(told.count == 1)
        // A machine that was not asked about is never watched.
        machine.notifyWhenQuiet = nil
        library.update(machine)
        library.pose(id, .init(running: true, usage: [Usage(cores: 1.6, memory: 1)]))
        for _ in 0..<120 { now += 1; library.watchQuiet(now: now) }
        library.pose(id, .init(running: true, usage: [Usage(cores: 0.0, memory: 1)]))
        for _ in 0..<600 { now += 1; library.watchQuiet(now: now) }
        #expect(told.count == 1)
    }

    @Test func aWindowOutOfSightCountsOnlyAfterItWasSeen() {
        var quiet = Quiet()
        // Never seen (it may belong to another process): never out of sight.
        quiet.add(windowVisible: false, now: start)
        #expect(!quiet.unseen(for: 1, now: start.addingTimeInterval(3600)))
        quiet.add(windowVisible: true, now: start.addingTimeInterval(10))
        quiet.add(windowVisible: false, now: start.addingTimeInterval(20))
        #expect(!quiet.unseen(for: 5, now: start.addingTimeInterval(200)))
        #expect(quiet.unseen(for: 5, now: start.addingTimeInterval(330)))
        quiet.add(windowVisible: true, now: start.addingTimeInterval(340))
        #expect(!quiet.unseen(for: 5, now: start.addingTimeInterval(4000)))
    }

    @Test func onlyAnOrdinaryWindowOfTheMachinesProcessesIsASight() {
        func window(_ pid: Int, layer: Int = 0, size: Double = 800, alpha: Double = 1) -> [String: Any] {
            ["kCGWindowOwnerPID": pid, "kCGWindowLayer": layer, "kCGWindowAlpha": alpha,
             "kCGWindowBounds": ["Width": size, "Height": size]]
        }
        #expect(WindowSight.hasWindow(in: [window(7)], owners: [7, 8]))
        #expect(!WindowSight.hasWindow(in: [window(9)], owners: [7, 8]))
        // Kept on top.
        #expect(WindowSight.hasWindow(in: [window(7, layer: 3)], owners: [7]))
        // In immersive mode (`LEVEL` of immersive.rs).
        #expect(WindowSight.hasWindow(in: [window(7, layer: 25)], owners: [7]))
        #expect(!WindowSight.hasWindow(in: [window(7, layer: 101)], owners: [7]))
        #expect(!WindowSight.hasWindow(in: [window(7, size: 10)], owners: [7]))
        #expect(!WindowSight.hasWindow(in: [window(7, alpha: 0)], owners: [7]))
        #expect(WindowSight.family(of: getpid()).contains(getpid()))
    }

    @MainActor private func library(in dir: URL) throws -> (Library, Machine) {
        setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
        let library = Library()
        library.schedulesItself = false
        library.stillLife = true
        let disk = dir.appendingPathComponent("d.img")
        try Data(count: 10).write(to: disk)
        let id = try #require(library.add(disk: disk))
        var machine = try #require(library.machines.first { $0.id == id })
        machine.cpus = 2
        library.update(machine)
        return (library, machine)
    }

    @MainActor @Test func anIdleMachineIsSuspendedOnceAndTriedAgainLaterIfThatFailed() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("autosuspend-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        var (library, machine) = try library(in: dir)
        machine.autoSuspend = .init(when: .idle, minutes: 3)
        library.update(machine)
        var suspended = 0
        library.autoSuspended = { _, _, _ in suspended += 1 }
        var now = start
        library.pose(machine.id, .init(running: true, usage: [Usage(cores: 1.0, memory: 1)]))
        for _ in 0..<600 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 0)
        library.pose(machine.id, .init(running: true, usage: [Usage(cores: 0.0, memory: 1)]))
        for _ in 0..<150 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 0)
        for _ in 0..<100 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 1)
        // Not at every second after, but again once a failed try is old enough.
        for _ in 0..<200 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 1)
        for _ in 0..<200 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 2)
    }

    @MainActor @Test func aMachineWhoseWindowIsOutOfSightIsSuspendedBusyOrNotAndOtherwiseLeftAlone() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("unseen-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        var (library, machine) = try library(in: dir)
        machine.autoSuspend = .init(when: .unseen, minutes: 2)
        library.update(machine)
        var suspended = 0
        var visible = true
        library.autoSuspended = { _, _, _ in suspended += 1 }
        library.windowVisible = { _ in visible }
        library.pose(machine.id, .init(running: true, pid: 4242, usage: [Usage(cores: 1.8, memory: 1)]))
        var now = start
        for _ in 0..<300 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 0)
        // Out of sight for less than the two minutes, then back.
        visible = false
        for _ in 0..<100 { now += 1; library.watchQuiet(now: now) }
        visible = true
        for _ in 0..<300 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 0)
        // Out of sight for good, however busy it is.
        visible = false
        for _ in 0..<150 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 1)
    }

    @MainActor @Test func aWindowThatWasNeverFoundDoesNotSuspendAnything() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("unfound-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        var (library, machine) = try library(in: dir)
        machine.autoSuspend = .init(when: .unseen, minutes: 1)
        library.update(machine)
        var suspended = 0
        library.autoSuspended = { _, _, _ in suspended += 1 }
        library.windowVisible = { _ in false }
        library.pose(machine.id, .init(running: true, pid: 4242, usage: [Usage(cores: 0.0, memory: 1)]))
        var now = start
        for _ in 0..<1000 { now += 1; library.watchQuiet(now: now) }
        #expect(suspended == 0)
    }

    @Test func autoSuspendIsKeptInTheMachineListAndOffForOldOnes() throws {
        let old = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(Machine(name: "m", system: .linux, disk: "d")))
        #expect(old.autoSuspend == nil)
        var machine = old
        machine.autoSuspend = .init(when: .unseen, minutes: 30)
        let back = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(machine))
        #expect(back.autoSuspend == .init(when: .unseen, minutes: 30))
    }

    @Test func aMachineListFromBeforeStillReadsAndTheSettingIsKept() throws {
        let old = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(Machine(name: "m", system: .linux, disk: "d")))
        #expect(old.notifyWhenQuiet == nil)
        var machine = old
        machine.notifyWhenQuiet = 7
        let back = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(machine))
        #expect(back.notifyWhenQuiet == 7)
    }
}

@Suite struct MacSuspendTests {
    private let idleRule = MacSuspend(idleMinutes: 30, batteryBelow: nil)
    private let batteryRule = MacSuspend(idleMinutes: nil, batteryBelow: 20)

    @Test func aMacLeftAloneLongEnoughSuspends() {
        let mac = MacSuspend.Mac(idleSeconds: 31 * 60, onBattery: false, batteryPercent: nil)
        #expect(idleRule.reason(for: mac) == .idle)
        #expect(idleRule.reason(for: .init(idleSeconds: 29 * 60, onBattery: false, batteryPercent: nil)) == nil)
    }

    @Test func aLowBatterySuspendsOnlyOnBattery() {
        #expect(batteryRule.reason(for: .init(idleSeconds: 0, onBattery: true, batteryPercent: 20)) == .lowBattery)
        #expect(batteryRule.reason(for: .init(idleSeconds: 0, onBattery: true, batteryPercent: 21)) == nil)
        // Plugged in, however low the charge: it is charging.
        #expect(batteryRule.reason(for: .init(idleSeconds: 0, onBattery: false, batteryPercent: 5)) == nil)
        // A Mac without a battery has no level to be low.
        #expect(batteryRule.reason(for: .init(idleSeconds: 0, onBattery: true, batteryPercent: nil)) == nil)
    }

    @Test func aLowBatteryCountsBeforeIdleness() {
        let both = MacSuspend(idleMinutes: 10, batteryBelow: 15)
        #expect(both.reason(for: .init(idleSeconds: 3600, onBattery: true, batteryPercent: 10)) == .lowBattery)
        #expect(both.reason(for: .init(idleSeconds: 3600, onBattery: true, batteryPercent: 50)) == .idle)
    }

    @Test func aRuleThatIsOffNeverSuspends() {
        let off = MacSuspend(idleMinutes: nil, batteryBelow: nil)
        #expect(!off.isOn)
        #expect(off.reason(for: .init(idleSeconds: 99_999, onBattery: true, batteryPercent: 1)) == nil)
    }

    @Test func aMachineJustStartedIsLeftAlone() {
        let low = MacSuspend.Mac(idleSeconds: 0, onBattery: true, batteryPercent: 5)
        #expect(batteryRule.reason(for: low, runningFor: 30) == nil)
        #expect(batteryRule.reason(for: low, runningFor: MacSuspend.grace) == .lowBattery)
    }

    @Test func theRuleIsKeptWithTheMachineAndAnOldOneHasNone() throws {
        var machine = Machine(name: "m", system: .linux, disk: "m.img")
        machine.macSuspend = idleRule
        let copy = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(machine))
        #expect(copy.macSuspend == idleRule)
        let old = try JSONDecoder().decode(Machine.self, from: Data(#"{"id":"\#(UUID().uuidString)","name":"o","system":"Linux","disk":"o.img","cpus":2,"memoryGB":4,"width":1920,"height":1200,"sound":true,"graphics":true,"acceleration":false}"#.utf8))
        #expect(old.macSuspend == nil)
    }

    @Test func aFailedSuspendIsNotTriedAgainAtTheNextLook() {
        let start = Date(timeIntervalSince1970: 1_000)
        #expect(MacSuspend.mayTry(since: nil, now: start))
        #expect(!MacSuspend.mayTry(since: start, now: start.addingTimeInterval(30)))
        #expect(MacSuspend.mayTry(since: start, now: start.addingTimeInterval(Library.suspendRetry)))
    }

    @Test func theMacCanBeReadAndHasBeenIdleForAWhileOrNot() {
        #expect(MacSuspend.idleSeconds() >= 0)
    }
}
