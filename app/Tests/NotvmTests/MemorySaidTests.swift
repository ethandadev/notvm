import Foundation
import Testing

@testable import Notvm

/// A process that only waits, to stand for a machine's.
private func waiting() throws -> Process {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/bin/sleep")
    process.arguments = ["60"]
    try process.run()
    return process
}

@MainActor @Test func theMemoryAMachineSaidStandsUntilItSaysAnother() throws {
    let keep = try Keep("memory-said")
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    library.stillLife = true
    let (first, second) = (try waiting(), try waiting())
    defer { [first, second].forEach { $0.terminate() } }
    func apply(_ process: Process, says bytes: UInt64?) throws -> UInt64? {
        let status = try #require(Control.Status("running \(process.processIdentifier) \(machine.disk)"))
        library.apply([machine.id: status], taken: bytes.map { [machine.id: $0] } ?? [:])
        return library.usage[machine.id]?.memory
    }
    // More than macOS counts for a program that waits.
    let said: UInt64 = 5 << 30
    // One that has never said: macOS's number.
    #expect(try #require(try apply(first, says: nil)) < said)
    #expect(try apply(first, says: said) == said)
    // Late, more than once.
    #expect(try apply(first, says: nil) == said)
    #expect(try apply(first, says: nil) == said)
    #expect(try apply(first, says: said + 1) == said + 1)
    #expect(library.history[machine.id]?.map(\.memory).suffix(4) == [said, said, said, said + 1])
    // Reset: it runs on in another process, which has not said anything yet.
    #expect(try #require(try apply(second, says: nil)) < said)
    #expect(try apply(second, says: said) == said)
    // Stopped, which takes two answers that do not come, and seen again.
    library.apply([:])
    library.apply([:])
    #expect(!library.running.contains(machine.id))
    #expect(library.usage[machine.id] == nil)
    #expect(try #require(try apply(second, says: nil)) < said)
}
