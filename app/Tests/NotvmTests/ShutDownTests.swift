import Foundation
import Testing

@testable import Notvm

/// One running machine whose power button is only noted. Each has a name of its own, by which its notices are found.
@MainActor
private final class Rig {
    let keep: Keep
    let machine: Machine
    private(set) var pressed = 0
    private(set) var told: [String] = []
    var library: Library { keep.library }

    init(_ name: String) throws {
        keep = try Keep("shutdown-\(name)")
        machine = try keep.add(Machine(name: name, system: .linux, disk: try keep.file("a.img").path))
        keep.library.stillLife = true
        keep.library.schedulesItself = false
        keep.library.mainWindowShown = { false }
        keep.library.powerButton = { [weak self] _, _ in self?.pressed += 1 }
        keep.library.notify = { [weak self] name, _, _ in self?.told.append(name) }
        run()
    }

    func run(pid: Int = 4242) {
        library.apply([machine.id: Control.Status("running \(pid) \(machine.disk)")!])
    }

    func powerOff() {
        library.apply([:])
        library.apply([:])
    }

    var notices: [Notice] { Notices.shared.items.filter { $0.text.contains(machine.name) } }

    func wait(_ seconds: TimeInterval) { library.advanceShutDowns(now: .now.advanced(by: .seconds(seconds))) }
}

@MainActor @Suite(.serialized) struct ShutDownTests {
    @Test func shutDownAllLeavesAMachineBeingSavedAlone() throws {
        let rig = try Rig("Saved")
        let other = try rig.keep.add(Machine(name: "Other", system: .linux, disk: try rig.keep.file("b.img").path))
        var pressed: [UUID] = []
        rig.library.powerButton = { pressed.append($1) }
        rig.library.pose(rig.machine.id, .init(running: true, suspending: true))
        rig.library.pose(other.id, .init(running: true))
        rig.library.shutDownAll()
        #expect(pressed == [other.id])
    }

    @Test func oneThatIgnoresItIsSaidOnceAndNotStoppedByItself() throws {
        let rig = try Rig("Stubborn")
        rig.library.shutDown(rig.machine.id)
        rig.wait(Restart.patience - 5)
        #expect(rig.notices.isEmpty)
        rig.wait(Restart.patience + 1)
        rig.wait(Restart.patience + 2)
        #expect(rig.notices.map(\.actions.count) == [1])
        #expect(rig.notices.first?.action?.title == "Force Stop…")
        #expect(rig.told == ["Stubborn"])
        #expect(rig.pressed == 1)
        #expect(rig.library.running.contains(rig.machine.id))
        // The button asks first.
        Notices.shared.perform(try #require(rig.notices.first))
        #expect(rig.library.stopping == rig.machine.id)
    }

    @Test func oneThatShutsDownIsNotSpokenOfAndItsNoticeGoes() throws {
        let rig = try Rig("Obedient")
        rig.library.shutDown(rig.machine.id)
        rig.powerOff()
        rig.wait(Restart.patience + 1)
        #expect(rig.notices.isEmpty)
        rig.run()
        rig.library.shutDown(rig.machine.id)
        rig.wait(Restart.patience + 1)
        #expect(rig.notices.count == 1)
        rig.powerOff()
        #expect(rig.notices.isEmpty)
    }

    @Test func aLaterRunIsNotBlamedForAnEarlierAsking() throws {
        let rig = try Rig("Again")
        rig.library.shutDown(rig.machine.id)
        rig.run(pid: 4343)
        rig.wait(Restart.patience + 1)
        #expect(rig.notices.isEmpty)
    }

    @Test func oneWhoseWaitIsCalledOffIsNotSpokenOf() throws {
        let rig = try Rig("Quitting")
        rig.library.shutDown(rig.machine.id)
        rig.library.callOffShutDownWaits()
        rig.wait(Restart.patience + 1)
        #expect(rig.notices.isEmpty)
        #expect(rig.told.isEmpty)
    }

    @Test func oneThatDoesNotAnswerIsNotSaidAgainLater() async throws {
        let rig = try Rig("Hungry")
        // The real button, on a disk that no machine answers for.
        rig.library.powerButton = { $0.request("shutdown", else: "\u{1}p", of: $1) }
        rig.library.shutDown(rig.machine.id)
        for _ in 0..<500 where rig.library.problem == nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(rig.library.problem != nil)
        rig.wait(Restart.patience + 1)
        #expect(rig.notices.isEmpty)
        #expect(rig.told.isEmpty)
    }

    @Test func askingAgainDoesNotPutTheNoticeOff() throws {
        let rig = try Rig("Impatient")
        let start = SuspendingClock.now
        rig.library.noteShutDown(of: rig.machine.id, now: start)
        rig.library.noteShutDown(of: rig.machine.id, now: start.advanced(by: .seconds(60)))
        rig.library.advanceShutDowns(now: start.advanced(by: .seconds(Restart.patience + 1)))
        #expect(rig.notices.count == 1)
        // Once said, asking again takes it back and counts anew.
        rig.library.shutDown(rig.machine.id)
        #expect(rig.notices.isEmpty)
        rig.wait(Restart.patience + 1)
        #expect(rig.notices.count == 1)
    }
}
