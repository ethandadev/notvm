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
