import Foundation
import Testing

@testable import Notvm

private let start = Date(timeIntervalSince1970: 1_800_000_000)

/// Look once a second; the steps that were not `nothing`, with the second each came at.
private func run(_ plan: inout ShutdownPlan, load: Double = 0, paused: Bool = false, from: Int, to: Int)
    -> [(Int, ShutdownPlan.Step)] {
    (from...to).compactMap { second in
        let step = plan.look(load: load, paused: paused, quietMinutes: 2, now: start.addingTimeInterval(Double(second)))
        return step == .nothing ? nil : (second, step)
    }
}

@Test func aTimedShutdownWarnsAMinuteAheadThenShutsDown() {
    var plan = ShutdownPlan(.minutes(30), now: start)
    let steps = run(&plan, from: 1, to: 1800)
    #expect(steps.map(\.0) == [1740, 1800])
    #expect(steps.map(\.1) == [.warn, .shutDown])
}

@Test func aMacThatSleptGivesTheWholeMinuteAgain() {
    var plan = ShutdownPlan(.minutes(30), now: start)
    #expect(plan.look(load: 0, paused: false, quietMinutes: 2, now: start.addingTimeInterval(7200)) == .warn)
    #expect(plan.due == start.addingTimeInterval(7260))
    #expect(plan.look(load: 0, paused: false, quietMinutes: 2, now: start.addingTimeInterval(9000)) == .warn)
    #expect(run(&plan, from: 9001, to: 9060).map(\.1) == [.shutDown])
}

@Test func aPausedMachineIsWarnedOfAgainOnceItRuns() {
    var plan = ShutdownPlan(.minutes(30), now: start)
    #expect(run(&plan, from: 1, to: 1750).map(\.1) == [.warn])
    #expect(run(&plan, paused: true, from: 1751, to: 2000).map(\.1) == [.withdraw])
    let after = run(&plan, from: 2001, to: 2061)
    #expect(after.map(\.0) == [2001, 2061])
    #expect(after.map(\.1) == [.warn, .shutDown])
}

@Test func whenFinishedNeedsWorkThenQuietAndGoingBackToWorkTakesTheWarningBack() {
    var plan = ShutdownPlan(.finished, now: start)
    // Never busy: there is nothing to have finished.
    #expect(run(&plan, from: 1, to: 600).isEmpty && plan.due == nil)
    #expect(run(&plan, load: 0.8, from: 601, to: 800).isEmpty)
    var second = 801
    while plan.look(load: 0, paused: false, quietMinutes: 2, now: start.addingTimeInterval(Double(second))) != .warn {
        second += 1
        guard second < 2000 else { break }
    }
    #expect(plan.warned && second > 920)
    #expect(run(&plan, load: 1, from: second + 1, to: second + 30).map(\.1) == [.withdraw])
    #expect(plan.due == nil)
}

@MainActor @Test func theWatchPressesThePowerButtonAndCancelOrAStoppedMachineDropsThePlan() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("later-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.schedulesItself = false
    library.stillLife = true
    let disk = dir.appendingPathComponent("d.img")
    try Data(count: 10).write(to: disk)
    let id = try #require(library.add(disk: disk))
    var pressed: [UUID] = []
    library.powerButton = { pressed.append($1) }
    let watch = MenuBarWatch()
    var warned = 0
    watch.warn = { _, _, _ in warned += 1 }
    // Not for a machine that is off.
    watch.shutDownLater(id, .minutes(30), in: library, now: start)
    #expect(watch.plans.isEmpty)
    library.pose(id, .init(running: true, usage: [Usage(cores: 8, memory: 1)]))

    watch.shutDownLater(id, .minutes(30), in: library, now: start)
    var now = start
    for _ in 0..<1750 { now += 1; watch.tick(library, now: now) }
    #expect(warned == 1 && watch.plans[id]?.warned == true && watch.busy == [id])
    watch.cancel(id)
    for _ in 0..<100 { now += 1; watch.tick(library, now: now) }
    #expect(pressed.isEmpty && watch.plans.isEmpty)

    watch.shutDownLater(id, .minutes(30), in: library, now: now)
    for _ in 0..<1800 { now += 1; watch.tick(library, now: now) }
    #expect(pressed == [id] && warned == 2 && watch.plans.isEmpty)

    watch.shutDownLater(id, .minutes(60), in: library, now: now)
    library.running.remove(id)
    watch.tick(library, now: now + 1)
    #expect(watch.plans.isEmpty && watch.busy.isEmpty)
}

@Test func theWarningsNotificationCanKeepTheMachineRunning() {
    let id = UUID()
    let content = NotificationRoute.content(title: "m", body: "b", id: id.uuidString + ".shutdown")
    #expect(content.categoryIdentifier == "shutdown")
    #expect(NotificationRoute.Category.shutdown.actions == [.keepRunning])
}

@Test(arguments: [true, false]) func timePausedOrAsleepIsNotQuietTime(paused: Bool) {
    var plan = ShutdownPlan(.finished, now: start)
    #expect(run(&plan, load: 0.8, from: 1, to: 300).isEmpty)
    // Quiet for less than the two minutes it takes, then an hour paused, or with the Mac asleep.
    #expect(run(&plan, from: 301, to: 370).isEmpty)
    if paused { #expect(run(&plan, paused: true, from: 371, to: 3970).isEmpty) }
    let steps = run(&plan, from: 3971, to: 4200)
    #expect(steps.first?.1 == .warn && (steps.first?.0 ?? 0) >= 4090)
}

@MainActor @Test func theButtonIsNotPressedOnAMachineBeingSuspended() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("later-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.schedulesItself = false
    library.stillLife = true
    let disk = dir.appendingPathComponent("d.img")
    try Data(count: 10).write(to: disk)
    let id = try #require(library.add(disk: disk))
    var pressed = 0
    library.powerButton = { _, _ in pressed += 1 }
    let watch = MenuBarWatch()
    watch.warn = { _, _, _ in }
    library.pose(id, .init(running: true, suspending: true))
    watch.shutDownLater(id, .minutes(30), in: library, now: start)
    var now = start
    for _ in 0..<2000 { now += 1; watch.tick(library, now: now) }
    #expect(pressed == 0 && watch.plans[id]?.warned == false)
}

@Test func workSeenBeforeTheChoiceCounts() {
    var seen = Quiet()
    for second in -120...0 { seen.add(load: 0.8, now: start.addingTimeInterval(Double(second))) }
    var plan = ShutdownPlan(.finished, now: start, quiet: seen)
    #expect(run(&plan, from: 1, to: 600).first?.1 == .warn)
}

@MainActor @Test func theQuitQuestionSaysThatAPlannedShutdownIsCalledOff() {
    let said = { AppDelegate.runningAlert(count: 1, canSuspend: true, planned: $0).informativeText }
    #expect(said(true).contains("called off") && !said(false).contains("called off"))
}
