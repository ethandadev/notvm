import Foundation
import Testing

@testable import Notvm

/// A running machine that says `answer` to everything, and keeps what it was asked.
@MainActor
private final class Forked {
    let keep: Keep
    let machine: Machine
    var answer = "ok"
    private(set) var asked: [String] = []

    init(_ name: String, change: (inout Machine) throws -> Void = { _ in }) throws {
        keep = try Keep(name)
        var machine = Machine(name: "Debian \(name)", system: .linux, disk: try keep.file("a.img").path)
        try change(&machine)
        try keep.add(machine)
        self.machine = machine
        keep.library.noteLaunch(of: machine)
        // Weak: the app may still ask something after the test has gone.
        keep.library.control = { [weak self] _, request, _ in
            self?.asked.append(request)
            return self?.answer
        }
        keep.library.apply([machine.id: Control.Status("running 4242 \(machine.disk)")!])
    }
}

@MainActor @Suite struct ForkTests {
    @Test func aForkIsListedAfterTheFirstWithTheHardwareItWasStartedWith() async throws {
        let forked = try Forked("fork") { $0.memoryGB = 3; $0.advanced.forward = "2222:22" }
        let after = Machine(name: "Last", system: .linux, disk: try forked.keep.file("b.img").path)
        try forked.keep.add(after)
        var changed = forked.machine
        changed.memoryGB = 5
        forked.keep.library.update(changed)
        let id = try #require(await forked.keep.library.fork(forked.machine.id))
        let machines = forked.keep.library.machines
        #expect(machines.map(\.id) == [forked.machine.id, id, after.id])
        let twin = machines[1]
        #expect(twin.name == "Debian fork fork")
        #expect(twin.memoryGB == 3 && twin.advanced.ports.isEmpty)
        #expect(forked.asked == ["fork \(twin.disk)"])
        #expect(forked.keep.library.launchRecord(of: id) == twin)
        #expect(forked.keep.library.activity.isEmpty)
    }

    @Test func aForkDoesNotCarryTheCrashesOfThe3DRenderer() async throws {
        let forked = try Forked("crashes") { $0.rendererCrashes = 1 }
        let id = try #require(await forked.keep.library.fork(forked.machine.id))
        let twin = try #require(forked.keep.library.machines.first { $0.id == id })
        #expect(twin.rendererCrashes == nil && forked.keep.listed(forked.machine)?.rendererCrashes == 1)
    }

    @Test func nothingIsListedWhereTheMachineCouldNotBeForked() async throws {
        let forked = try Forked("refused")
        forked.answer = "this machine cannot be forked while it runs with a writable USB drive"
        #expect(await forked.keep.library.fork(forked.machine.id) == nil)
        #expect(forked.keep.library.machines.count == 1)
        #expect(forked.keep.library.problem
            == "This machine cannot be forked while it runs with a writable USB drive.")
    }

    @Test func anEjectedInstallerStaysWithTheFirst() async throws {
        var installer = ""
        let forked = try Forked("ejected") {
            installer = $0.disk + ".setup.img"
            try Data([0]).write(to: URL(fileURLWithPath: installer))
            $0.installer = installer
        }
        let drive = try #require(forked.keep.library.drives(of: forked.machine.id).first)
        await forked.keep.library.ejectDrive(drive, from: forked.machine.id)
        let id = try #require(await forked.keep.library.fork(forked.machine.id))
        #expect(forked.keep.library.machines.first { $0.id == id }?.installer == nil)
    }

    @Test func theNameIsOneStillFreeOnceTheForkIsWritten() async throws {
        let forked = try Forked("name")
        let other = Machine(name: "Debian name fork", system: .linux, disk: try forked.keep.file("b.img").path)
        forked.keep.library.control = { [keep = forked.keep] _, request, _ in
            guard request.hasPrefix("fork ") else { return "ok" }
            try? keep.add(other)
            return "ok"
        }
        let id = try #require(await forked.keep.library.fork(forked.machine.id))
        let names = forked.keep.library.machines.map(\.name)
        #expect(Set(names).count == names.count && forked.keep.library.machines.contains { $0.id == id })
    }

    @Test func theRunDecidesWhetherItThrowsAwayItsChangesNotTheSettingSince() async throws {
        let forked = try Forked("toggled")
        var changed = forked.machine
        changed.disposable = true
        forked.keep.library.update(changed)
        let id = try #require(await forked.keep.library.fork(forked.machine.id))
        #expect(forked.keep.library.machines.first { $0.id == id }?.disposable == nil)
    }

    @Test func aForkOfAMachineResumedWithOtherSettingsHasThose() async throws {
        let forked = try Forked("resumed") { $0.memoryGB = 3 }
        forked.keep.library.apply([:])
        _ = try forked.keep.file("a.img.suspend")
        var changed = forked.machine
        changed.memoryGB = 5
        forked.keep.library.update(changed)
        forked.keep.library.noteLaunch(of: changed)
        forked.keep.library.apply([changed.id: Control.Status("running 4243 \(changed.disk)")!])
        let id = try #require(await forked.keep.library.fork(changed.id))
        #expect(forked.keep.library.machines.first { $0.id == id }?.memoryGB == 5)
    }

    @Test func whatRefusesAForkIsSaidWithoutAsking() async throws {
        let cases: [(String, (inout Machine) -> Void)] = [
            ("second", { $0.secondDisk = "/tmp/data.ndisk" }),
            ("disposable", { $0.disposable = true }),
            ("nvram", { $0.advanced.options = "--nvram /tmp/v" }),
        ]
        for (name, change) in cases {
            let forked = try Forked(name, change: change)
            #expect(forked.keep.library.whyNotForked(forked.machine.id) != nil, "\(name)")
            #expect(await forked.keep.library.fork(forked.machine.id) == nil)
            #expect(forked.asked.isEmpty)
        }
        let stick = try Forked("stick")
        await stick.keep.library.attachDrive(try stick.keep.file("stick.img"), to: stick.machine.id)
        #expect(stick.keep.library.whyNotForked(stick.machine.id)?.contains("stick.img") == true)
    }
}
