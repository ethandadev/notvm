import Foundation
import Testing
import UserNotifications
import os

@testable import Notvm

// Every figure here is made up: no volume of the Mac is filled, or read.
private let gb: Int64 = 1_000_000_000

@Test func theLimitsSuitTheSizeOfTheVolume() {
    func limits(_ total: Int64?) -> [Int64] { [RoomLimits(total: total).pause, RoomLimits(total: total).warn] }
    #expect(limits(8 * gb) == [800_000_000, 1_600_000_000])
    #expect(limits(64 * gb) == [gb, 5 * gb])
    #expect(limits(250 * gb) == [2_500_000_000, 12_500_000_000])
    #expect(limits(2000 * gb) == [3 * gb, 15 * gb])
    // A size that cannot be read is taken for a common one.
    #expect(limits(nil) == limits(500 * gb))
    #expect(limits(0) == limits(500 * gb))
}

private let limits = RoomLimits(total: 250 * gb)

private func look(_ watch: inout RoomWatch, _ free: Int64, paused: Bool = false, canPause: Bool = true) -> RoomWatch.Step {
    watch.look(free: free, limits: limits, paused: paused, canPause: canPause)
}

@Test func itIsSaidOnceThenPausedThenLeftAloneOnceResumed() {
    var watch = RoomWatch()
    var steps = [look(&watch, 100 * gb), look(&watch, 12 * gb), look(&watch, 11 * gb), look(&watch, 13 * gb)]
    #expect(steps == [.nothing, .warn, .nothing, .nothing])
    steps = [look(&watch, 2 * gb), look(&watch, 2 * gb), look(&watch, 2 * gb, paused: true), look(&watch, 2 * gb, paused: true)]
    #expect(steps == [.pause, .nothing, .nothing, .nothing])
    #expect(watch.hold == .held)
    // Resumed, and the room has not grown: not paused again for that.
    steps = [look(&watch, 2 * gb), look(&watch, 1_800_000_000), look(&watch, 1_100_000_000)]
    #expect(steps == [.nothing, .nothing, .nothing])
    #expect(watch.floor(limits) == gb)
    // It goes on running out: paused once more, with half as much left.
    #expect(look(&watch, 900_000_000) == .pause)
}

@Test func roomMadeGivesBackTheLimits() {
    var watch = RoomWatch()
    _ = look(&watch, gb)
    _ = look(&watch, gb, paused: true)
    _ = look(&watch, gb)
    #expect(watch.floor(limits) == 500_000_000)
    #expect(look(&watch, 40 * gb) == .nothing)
    #expect(watch.floor(limits) == limits.pause)
    #expect(!watch.warned)
    #expect(look(&watch, 10 * gb) == .warn)
}

@Test func nothingIsPausedThatIsPausedOrCannotBeAndAFailedPauseIsAskedAgain() {
    var watch = RoomWatch()
    // Paused by the person, or a machine with no such control: said only.
    var steps = [look(&watch, gb, paused: true), look(&watch, gb, canPause: false), look(&watch, gb)]
    #expect(steps == [.warn, .nothing, .pause])
    watch.pauseFailed()
    #expect(look(&watch, gb) == .pause)
    // Asked and never seen paused: asked again after a few looks.
    steps = (0..<5).map { _ in look(&watch, gb) }
    #expect(steps == [.nothing, .nothing, .nothing, .nothing, .pause])
    // Resumed with almost nothing left: the person's word, and no more pauses.
    var last = RoomWatch()
    _ = look(&last, 300_000_000)
    _ = look(&last, 300_000_000, paused: true)
    _ = look(&last, 300_000_000)
    #expect(last.floor(limits) == 0)
    #expect(look(&last, 1) == .nothing)
}

@Test func theLooksComeSoonerAsTheRoomGoes() {
    #expect(RoomWatcher.wait(sparing: 500 * gb) == 30)
    #expect(RoomWatcher.wait(sparing: 9 * gb) == 6)
    #expect(RoomWatcher.wait(sparing: 0) == 2)
    #expect(RoomWatcher.wait(sparing: -gb) == 2)
}

@MainActor @Test func aMachineWithNoRoomIsPausedAndToldOfAndResumes() async throws {
    let keep = try Keep("room")
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    library.stillLife = true
    let asked = OSAllocatedUnfairLock(initialState: [String]())
    library.control = { _, request, _ in
        asked.withLock { $0.append(request) }
        return "ok"
    }
    var told: [(String, String)] = []
    library.notify = { _, body, id in told.append((body, id)) }
    library.appIsInFront = { false }
    library.room.read = { _ in .init(free: gb / 2, total: 250 * gb, volume: "Made up") }
    library.pose(machine.id, .init(running: true, pid: 99_999))
    await library.lookAtRoom(now: 0)
    #expect(asked.withLock { $0 } == ["pause"])
    #expect(told.map(\.1) == [machine.id.uuidString + ".room"])
    #expect(told.first?.0.contains("Made up") == true)
    library.pose(machine.id, .init(running: true, paused: true, pid: 99_999))
    await library.lookAtRoom(now: 10)
    #expect(library.room.watches[machine.id]?.hold == .held)
    #expect(NotificationRoute.step("unpause", machine: machine.id, in: library) == .unpause(machine.id))
    #expect(NotificationRoute.step("storage", machine: machine.id, in: library) == .storage)
    // Resume is the usual one, which asks nothing of the room.
    library.togglePause(machine.id)
    for _ in 0..<100 where asked.withLock({ $0.count }) < 2 { try await Task.sleep(for: .milliseconds(10)) }
    #expect(asked.withLock { $0 } == ["pause", "resume"])
    library.pose(machine.id, .init(running: true, pid: 99_999))
    await library.lookAtRoom(now: 20)
    #expect(asked.withLock { $0 } == ["pause", "resume"])
    #expect(told.count == 1)
    // Gone, and with it what was noted.
    library.running = []
    library.tickRoom(now: 30)
    #expect(library.room.watches.isEmpty)
}

/// Resumed at once, before the next look at the room: that is the person's word all the same.
@MainActor @Test func aMachineResumedBeforeTheNextLookIsNotPausedAgain() async throws {
    let keep = try Keep("room-quick")
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    library.stillLife = true
    let asked = OSAllocatedUnfairLock(initialState: 0)
    library.control = { _, _, _ in
        asked.withLock { $0 += 1 }
        return "ok"
    }
    library.notify = { _, _, _ in }
    library.room.read = { _ in .init(free: gb, total: 250 * gb, volume: "Made up") }
    library.pose(machine.id, .init(running: true, pid: 99_999))
    await library.lookAtRoom(now: 0)
    library.pose(machine.id, .init(running: true, paused: true, pid: 99_999))
    library.tickRoom(now: 0.5)
    #expect(library.room.watches[machine.id]?.hold == .held)
    library.pose(machine.id, .init(running: true, pid: 99_999))
    // Looked at right away, not when the next look was due.
    library.tickRoom(now: 1)
    #expect(library.room.looking)
    try await until("the look") { !library.room.looking }
    for second in 2..<12 { await library.lookAtRoom(now: Double(second)) }
    #expect(asked.withLock { $0 } == 1)
    #expect(library.room.watches[machine.id]?.lowered == gb / 2)
}
