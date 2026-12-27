import Foundation
import Testing

@testable import Notvm

/// A machine that has just stopped with an error, with `words` in its log, or no log at all.
@MainActor private func stopped(_ name: String, log words: String? = "[notvm] something broke\n") throws
    -> (keep: Keep, id: UUID, log: URL) {
    let keep = try Keep("open-log-\(name)")
    keep.library.machineLogs = keep.folder
    let machine = Machine(name: name, system: .linux, disk: try keep.file("a.img").path)
    try keep.add(machine)
    let log = keep.library.log(of: machine.id)
    if let words { try Data(words.utf8).write(to: log) }
    keep.library.problem = "It stopped."
    keep.library.problemMachine = machine.id
    return (keep, machine.id, log)
}

@MainActor @Test func theLogIsOfferedWhenThereIsSomethingInIt() throws {
    let (keep, _, log) = try stopped("there")
    #expect(keep.library.offeredLog == log)
    var opened: [URL] = [], revealed: [URL] = []
    keep.library.showLog(log, kept: nil, open: { opened.append($0); return true }, reveal: { revealed.append($0) })
    #expect(opened == [log])
    #expect(revealed.isEmpty)
}

@MainActor @Test func aLogThatCannotBeOpenedIsShownInTheFinder() throws {
    let (keep, _, log) = try stopped("no-program")
    var revealed: [URL] = []
    keep.library.showLog(log, kept: nil, open: { _ in false }, reveal: { revealed.append($0) })
    #expect(revealed == [log])
}

@MainActor @Test func noLogIsOfferedWhenThereIsNoneOrItIsEmpty() throws {
    #expect(try stopped("none", log: nil).keep.library.offeredLog == nil)
    #expect(try stopped("empty", log: "").keep.library.offeredLog == nil)
}

@MainActor @Test func aLinkWhereTheLogBelongsIsNeverOpened() throws {
    let (keep, _, log) = try stopped("link", log: nil)
    let other = try keep.file("secret", "not a log")
    try FileManager.default.createSymbolicLink(at: log, withDestinationURL: other)
    #expect(keep.library.offeredLog == nil)
    // Nor one put there after the button was drawn.
    keep.library.showLog(log, kept: nil, open: { _ in Issue.record("opened a link"); return true },
                         reveal: { _ in Issue.record("showed a link") })
}

@MainActor @Test func theOtherButtonsLeaveNoRoomForIt() throws {
    let (keep, id, _) = try stopped("crowded")
    keep.library.crashReport = keep.folder.appendingPathComponent("crash.txt")
    #expect(keep.library.offeredLog == nil)
    keep.library.crashReport = nil
    keep.library.problemResume = id
    #expect(keep.library.offeredLog == nil)
    keep.library.problemResume = nil
    keep.library.problemMachine = nil
    #expect(keep.library.offeredLog == nil)
}

@MainActor @Test func aThrownAwayMachinesLogIsOpenedFromACopy() throws {
    let (keep, id, log) = try stopped("thrown", log: "what happened\n")
    let machine = try #require(keep.library.machines.first { $0.id == id })
    let kept = try #require(keep.library.keepForReport(machine))
    defer { try? FileManager.default.removeItem(at: kept) }
    try FileManager.default.removeItem(at: log)
    keep.library.problemKept = kept
    let offered = try #require(keep.library.offeredLog)
    #expect(offered == kept.appendingPathComponent("\(id.uuidString).log"))

    var opened: [URL] = []
    keep.library.showLog(offered, kept: kept, open: { opened.append($0); return true }, reveal: { _ in })
    let copy = try #require(opened.first)
    defer { try? FileManager.default.removeItem(at: copy.deletingLastPathComponent()) }
    // What was kept has gone, as with OK, and the copy is the user's alone.
    #expect(!FileManager.default.fileExists(atPath: kept.path))
    #expect(try String(contentsOf: copy, encoding: .utf8) == "what happened\n")
    let folder = try FileManager.default.attributesOfItem(atPath: copy.deletingLastPathComponent().path)
    #expect(folder[.posixPermissions] as? Int == 0o700)
}
