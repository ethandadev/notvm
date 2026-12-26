import Foundation
import Testing

@testable import Notvm

@MainActor
@Test func aLogThatDidNotGrowIsNotReadAgain() throws {
    let machine = Machine(name: "Quiet", system: .linux, disk: "/nowhere/quiet.img")
    let keep = try Keep("console", machines: [machine])
    let library = keep.library
    library.machineLogs = keep.folder
    let log = keep.folder.appendingPathComponent("\(machine.id.uuidString).log")
    try Data("\u{1B}[32mlogin:\u{1B}[0m".utf8).write(to: log)

    library.loadConsole(machine.id)
    #expect(library.consoles[machine.id] == "login:")
    for _ in 0..<5 { library.loadConsole(machine.id) }
    #expect(library.consoleReads == 1)

    let end = try FileHandle(forWritingTo: log)
    try end.seekToEnd()
    try end.write(contentsOf: Data(" root".utf8))
    try end.close()
    library.loadConsole(machine.id)
    #expect(library.consoles[machine.id] == "login: root")

    // The next run writes a file of its own.
    try FileManager.default.removeItem(at: log)
    try Data("other: root".utf8).write(to: log)
    library.loadConsole(machine.id)
    #expect(library.consoles[machine.id] == "other: root")
    #expect(library.consoleReads == 3)
}
