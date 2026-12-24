import Foundation
import Testing

@testable import Notvm

@Test func theHelperIsRunOnceOrInstalledByTheLinesInTheDocumentation() throws {
    let docs = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appendingPathComponent("../../../docs/sharing.md").standardizedFileURL
    let text = try String(contentsOf: docs, encoding: .utf8)
    let lines = HelperCommand.lines(for: .custom)
    #expect(lines.map(\.system) == [.linux, .linux, .windows, .windows])
    for command in lines where command.installs { #expect(text.contains(command.line), "\(command.line)") }
    #expect(HelperCommand.lines(for: .linux).map(\.system) == [.linux, .linux])
    #expect(HelperCommand.lines(for: .windows).map(\.system) == [.windows, .windows])
}

@Test func aLineIsTypedWithoutReturn() {
    for command in HelperCommand.lines(for: .custom) {
        #expect(Library.typed(command.line) == command.line)
    }
    #expect(Library.typed("a\\b\r\nc\td\n") == "a\\\\b\\nc\\td\\n")
}

@Test func aLineCanBeTypedOnlyIntoARunThatServesTheHelper() {
    #expect(HelperCommand.cannotType(running: true, paused: false, serves: true) == nil)
    #expect(HelperCommand.cannotType(running: true, paused: false, serves: false)
        == "Shut the machine down and start it again first.")
    #expect(HelperCommand.cannotType(running: false, paused: false, serves: false)
        == "Start the machine to have a line typed into it.")
    #expect(HelperCommand.cannotType(running: true, paused: true, serves: true) != nil)
}

@MainActor @Test func whatARunServesIsReadFromItsRecordAndNotTheSettingNow() throws {
    let keep = try Keep("helper")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.helper = true
    try keep.add(machine)
    let record = keep.library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json")
    #expect(!keep.library.servesHelper(machine.id))
    var started = machine
    started.helper = nil
    try JSONEncoder().encode(started).write(to: record)
    #expect(!keep.library.servesHelper(machine.id))
    try JSONEncoder().encode(machine).write(to: record)
    #expect(keep.library.servesHelper(machine.id))
}
