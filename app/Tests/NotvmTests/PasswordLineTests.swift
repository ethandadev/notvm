import Foundation
import Testing

@testable import Notvm

/// A library with a stand-in engine that writes down all it reads, which can start a machine with an encrypted disk.
@MainActor private final class Bench {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("password-\(UUID().uuidString)")
    let library: Library
    let machine: Machine
    var kept: String?
    var typed = "typed password"
    var asked = 0

    init(status: Int = 0, complaint: String = "") throws {
        for path in ["target/release/notvm", "artifacts/notvm-efi.fd"] {
            let file = dir.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data("#!/bin/sh\ncat >> \"\(dir.path)/input\"\necho '\(complaint)' >&2\nexit \(status)\n".utf8)
                .write(to: file)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        }
        setenv("NOTVM_LIBRARY", dir.path, 1)
        setenv("NOTVM_ROOT", dir.path, 1)
        library = Library()
        unsetenv("NOTVM_ROOT")
        machine = Machine(name: "m", system: .linux, disk: dir.appendingPathComponent("a.nenc").path)
        library.machines = [machine]
        try Data().write(to: URL(fileURLWithPath: machine.disk))
        library.diskSecrets = DiskSecrets(
            saved: { [unowned self] _ in kept },
            save: { [unowned self] in kept = $1; return true },
            ask: { [unowned self] _ in asked += 1; return (typed, false) },
            askChange: { [unowned self] _, _ in (typed, "new password") })
    }

    deinit { try? FileManager.default.removeItem(at: dir) }

    /// What the engine has read since this was last asked.
    func read() -> String {
        let file = dir.appendingPathComponent("input")
        defer { try? FileManager.default.removeItem(at: file) }
        return (try? String(contentsOf: file, encoding: .utf8)) ?? ""
    }

    /// Start the machine and wait for the stand-in to end. False if it was not started.
    func start() async throws -> Bool {
        guard library.start(library.machines[0]) else { return false }
        try library.inputs[machine.id]?.fileHandleForWriting.close()
        for _ in 0..<3000 where library.processes[machine.id] != nil { try await Task.sleep(for: .milliseconds(10)) }
        return true
    }
}

@Test @MainActor func aPasswordWithOneLineBreakAtItsEndOpensADiskAsItDidIn150() async throws {
    let bench = try Bench()
    for end in ["\n", "\r\n", "\r"] {
        bench.kept = "typed password" + end
        #expect(try await bench.start())
        #expect(bench.read() == "typed password\n")
        await bench.library.growEncrypted(bench.machine, toGigabytes: 2)?.value
        #expect(bench.read() == "typed password\n")
        bench.typed = "typed password" + end
        bench.kept = nil
        #expect(try await bench.start())
        #expect(bench.read() == "typed password\n")
        await bench.library.growEncrypted(bench.machine, toGigabytes: 2)?.value
        #expect(bench.read() == "typed password\n")
        await bench.library.changePassword(bench.machine)
        #expect(bench.read() == "typed password\nnew password\n")
    }
    #expect(bench.library.problem == nil)
}

@Test @MainActor func aPasswordWithALineBreakInItIsAskedForAgain() async throws {
    let bench = try Bench()
    for bad in ["typed\npassword", "typed\rpassword", "typed password\n\n"] {
        bench.library.unopened = []
        bench.kept = bad
        bench.library.problem = nil
        #expect(try await !bench.start())
        #expect(bench.library.problem?.contains("Type it again") == true && bench.read() == "")
        let before = bench.asked
        #expect(try await bench.start())
        #expect(bench.asked == before + 1 && bench.read() == "typed password\n")
    }
}

@Test @MainActor func aSavedPasswordThatCannotGrowADiskIsNotTriedAgain() async throws {
    for (saved, complaint) in [("typed\npassword", ""), ("old password", "notvm: Wrong password.")] {
        let bench = try Bench(status: complaint.isEmpty ? 0 : 1, complaint: complaint)
        bench.kept = saved
        await bench.library.growEncrypted(bench.machine, toGigabytes: 2)?.value
        #expect(bench.library.problem != nil && bench.asked == 0)
        _ = bench.read()
        await bench.library.growEncrypted(bench.machine, toGigabytes: 2)?.value
        #expect(bench.asked == 1 && bench.read() == "typed password\n")
    }
}

@Test @MainActor func aSecondDisksPasswordLosesItsOneLineBreakAtTheEndToo() async throws {
    let bench = try Bench()
    var machine = bench.machine
    machine.secondDisk = bench.dir.appendingPathComponent("b.nenc").path
    try Data().write(to: URL(fileURLWithPath: machine.secondDisk!))
    bench.library.machines = [machine]
    bench.kept = "typed password\n"
    bench.library.diskSecrets.savedSecond = { _ in "second password\r\n" }
    #expect(try await bench.start())
    #expect(bench.read() == "typed password\nsecond password\n")
}
