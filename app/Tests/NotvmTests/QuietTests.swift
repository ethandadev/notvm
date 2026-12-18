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

    @Test func aMachineListFromBeforeStillReadsAndTheSettingIsKept() throws {
        let old = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(Machine(name: "m", system: .linux, disk: "d")))
        #expect(old.notifyWhenQuiet == nil)
        var machine = old
        machine.notifyWhenQuiet = 7
        let back = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(machine))
        #expect(back.notifyWhenQuiet == 7)
    }
}
