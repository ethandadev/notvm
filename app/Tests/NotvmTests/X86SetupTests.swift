import Foundation
import Testing
@testable import Notvm

@MainActor struct X86SetupTests {
    @Test func theProgramIsRunOnTheMachineOfTheDisk() {
        let setup = X86Setup()
        setup.user = "lab"
        #expect(setup.arguments(.plan, disk: "/m/d.img")
            == ["guest", "x86-setup", "/m/d.img", "--user", "lab", "--engine", "box64", "--plan"])
        setup.engine = .fex
        setup.rootFS = true
        setup.key = "/k"
        #expect(setup.arguments(.apply, disk: "d").suffix(5)
            == ["fex", "--identity", "/k", "--rootfs", "--yes"])
        #expect(!setup.arguments(.check, disk: "d").contains("--rootfs"))
        #expect(setup.arguments(.remove, disk: "d").suffix(2) == ["--remove", "--yes"])
        setup.engine = .box64
        #expect(!setup.arguments(.apply, disk: "d").contains("--rootfs"))
    }

    @Test func aMachineLimitedToThisMacIsNotOfferedASetUp() {
        var machine = Machine(name: "Debian", system: .linux, disk: "d.img")
        #expect(X86Setup.canSetUp(machine))
        machine.reach = .hostOnly
        #expect(X86Setup.isFor(machine) && !X86Setup.canSetUp(machine))
    }

    @Test func theReasonIsTheScriptsOwnLine() {
        let log = """
            notvm: forwarded 127.0.0.1:5 to the guest's ssh, for as long as the machine runs
            x86-setup: no box64 package in this guest's apt sources
            notvm: the setup failed in the guest (its messages are above)
            """
        #expect(X86Setup.reason(in: log) == "no box64 package in this guest's apt sources")
        #expect(X86Setup.reason(in: "Permission denied\nnotvm: ssh to a@b:1 failed\n") == "ssh to a@b:1 failed")
        #expect(X86Setup.reason(in: "FEX-Emu is packaged only for Ubuntu\nnotvm: the plan failed (its messages are above)")
            == "FEX-Emu is packaged only for Ubuntu")
        #expect(X86Setup.reason(in: "") == nil)
    }

    /// A stand-in for the program: its output is kept and its end is told apart.
    @Test(arguments: [("/usr/bin/true", true), ("/usr/bin/false", false)])
    func theEndIsClear(program: String, works: Bool) async throws {
        let setup = X86Setup()
        setup.run(.check, binary: URL(fileURLWithPath: program), disk: "d")
        for _ in 0..<100 where setup.isRunning { try await Task.sleep(for: .milliseconds(50)) }
        #expect(setup.phase == (works ? .succeeded(.check) : .failed(.check, nil)))
    }
}
