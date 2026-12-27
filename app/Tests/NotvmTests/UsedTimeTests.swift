import Foundation
import Testing

@testable import Notvm

@Test func timeOnIsCountedButNotWhilePaused() {
    var clock = UseClock(nil, began: 500, now: 100, paused: false)
    let saved1 = clock.tick(now: 160, paused: false)
    #expect(!saved1)
    #expect((clock.total, clock.run) == (60, 60))
    // Pausing is written down at once, and nothing is counted until it goes on.
    let saved2 = clock.tick(now: 161, paused: true)
    #expect(saved2)
    let saved3 = clock.tick(now: 900, paused: true)
    #expect(!saved3)
    let saved4 = clock.tick(now: 901, paused: false)
    #expect(saved4)
    let saved5 = clock.tick(now: 911, paused: false)
    #expect(!saved5)
    #expect((clock.total, clock.run) == (70, 70))
    // Written seldom: only once five minutes more have been counted.
    _ = clock.written(running: true)
    let saved6 = clock.tick(now: 1210, paused: false)
    #expect(!saved6)
    let saved7 = clock.tick(now: 1211, paused: false)
    #expect(saved7)
}

@Test func theCountCarriesOnOverAQuitOfTheApp() {
    let kept = MachineUse(total: 1000, run: 400, began: 500, mark: 100)
    // The same run, found again: it was on all the while.
    let same = UseClock(kept, began: 500, now: 700, paused: false)
    #expect((same.total, same.run) == (1600, 1000))
    // Found paused: when it was paused is not known.
    let paused = UseClock(kept, began: 500, now: 700, paused: true)
    #expect((paused.total, paused.run) == (1000, 400))
    // Written while paused: nothing has been counted since.
    var off = kept
    off.mark = nil
    #expect(UseClock(off, began: 500, now: 700, paused: false).run == 400)
    // Another run, and after a restart of the Mac, begins at nothing and keeps the total.
    let next = UseClock(kept, began: 9000, now: 20, paused: false)
    #expect((next.total, next.run) == (1000, 0))
}

@Test func aLengthOfUseIsSaidInHoursAndMinutes() {
    #expect(UsedTime.words(minutes: 0) == "less than 1 min")
    #expect(UsedTime.words(minutes: 14) == "14 min")
    #expect(UsedTime.words(minutes: 134) == "2 h 14 min")
}

@MainActor @Test func useIsKeptWithTheMachineAndACopyHasNone() async throws {
    let keep = try Keep("used")
    try keep.fakeTool()
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    library.stillLife = true
    library.runStarted = { _ in Date(timeIntervalSince1970: 500) }
    library.pose(machine.id, .init(running: true, pid: 99_999))
    library.tickUse(now: 0)
    #expect(keep.listed(machine)?.use == nil)
    library.tickUse(now: 600)
    #expect(keep.listed(machine)?.use == MachineUse(total: 600, run: 600, began: 500, mark: 600))
    #expect(library.minutesOn(machine.id) == 10)
    library.running = []
    library.tickUse(now: 700)
    #expect(keep.listed(machine)?.use == MachineUse(total: 600, run: 600, began: 500, mark: nil))
    #expect(library.minutesUsed(machine.id) == 10)
    let saved = Library().machines.first { $0.id == machine.id }
    #expect(saved?.use?.total == 600)
    let twin = try #require(await library.duplicate(machine))
    #expect(library.machines.first { $0.id == twin }?.use == nil)
}

@Test func anImportedMachineBeginsAtNothing() {
    var machine = Machine(name: "a", system: .linux, disk: "/a.img")
    machine.use = MachineUse(total: 5, run: 5)
    #expect(machine.imported().use == nil)
}

/// A restart inside the machine carries on in another process, which is the one found after notvm is opened again.
@MainActor @Test func theCountOutlivesARestartInsideTheMachine() throws {
    let keep = try Keep("used-reset")
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    library.stillLife = true
    library.runStarted = { Date(timeIntervalSince1970: Double($0)) }
    library.pose(machine.id, .init(running: true, pid: 500))
    library.tickUse(now: 0)
    library.tickUse(now: 60)
    library.pose(machine.id, .init(running: true, pid: 900))
    library.tickUse(now: 61)
    #expect(keep.listed(machine)?.use == MachineUse(total: 61, run: 61, began: 900, mark: 61))
    #expect(UseClock(keep.listed(machine)?.use, began: 900, now: 161, paused: false).run == 161)
}
