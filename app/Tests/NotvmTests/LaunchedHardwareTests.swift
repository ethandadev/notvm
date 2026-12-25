import Foundation
import Testing

@testable import Notvm

@Test func suspendingKeepsWhatWasNotedOrChangedWhileTheMachineRan() {
    // The launch record is written just before the machine starts, so it has the old start time and no pin.
    var started = Machine(name: "a", system: .linux, disk: "/tmp/a.img")
    started.lastStarted = Date(timeIntervalSince1970: 100)
    var now = started
    now.cpus = started.cpus + 1
    now.lastStarted = Date(timeIntervalSince1970: 200)
    now.pinned = true
    now.tags = ["work"]
    now.macSuspend = MacSuspend(idleMinutes: 30, batteryBelow: nil)
    now.name = "renamed"
    now.accent = "teal"
    now.glyph = "flask"
    now.sshUser = "ada"
    // A port added while it ran, and opened then.
    now.advanced.forward = "8080:80"

    let kept = Library.keepingLaunchedHardware(started, now: now)
    #expect(kept.cpus == started.cpus)
    #expect(kept.lastStarted == now.lastStarted)
    #expect(kept.pinned == true)
    #expect(kept.tags == ["work"])
    #expect(kept.macSuspend == now.macSuspend)
    #expect(kept.name == "renamed")
    #expect(kept.accent == "teal")
    #expect(kept.glyph == "flask")
    #expect(kept.sshUser == "ada")
    #expect(kept.advanced.forward == "8080:80")
}

/// A machine with more cores now than the record of an earlier start, found running outside the app and suspended.
@MainActor
private func suspendedOutside(_ name: String, recordAge: TimeInterval) throws -> (now: Int, after: Int, waiting: Bool?) {
    let keep = try Keep(name)
    var machine = Machine(name: "a", system: .linux, disk: try keep.file("a.img").path)
    var earlier = machine
    earlier.cpus = 1
    machine.cpus = 4
    try keep.add(machine)
    let library = keep.library
    library.stillLife = true
    let record = library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json")
    try JSONEncoder().encode(earlier).write(to: record)
    let began = Date.now
    try FileManager.default.setAttributes([.modificationDate: began - recordAge], ofItemAtPath: record.path)
    library.runStarted = { _ in began }
    library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
    let waiting = library.changesWaiting(machine)
    try keep.file("a.img.suspend")
    library.apply([:])
    library.apply([:])
    return (4, try #require(keep.listed(machine)).cpus, waiting)
}

@MainActor @Test func aRecordOfAnEarlierRunIsNotAppliedToOneStartedOutsideTheApp() throws {
    let stale = try suspendedOutside("stale", recordAge: 3600)
    #expect(stale.after == stale.now)
    #expect(stale.waiting == nil)
    // The record written for this very run still is.
    let own = try suspendedOutside("own", recordAge: 1)
    #expect(own.after == 1)
    #expect(own.waiting == true)
}

@Test func aProcessSaysWhenItBegan() throws {
    let began = try #require(Control.runStarted(ProcessInfo.processInfo.processIdentifier))
    #expect(began <= .now && began > .now - 3600)
}

/// Saved outside the app while it was closed, with more cores than the record of an earlier start says.
@MainActor @Test func aResumeThatWorkedTakesTheRecordsPlace() async throws {
    let keep = try Keep("resumed")
    var machine = Machine(name: "a", system: .linux, disk: try keep.file("a.img").path)
    var earlier = machine
    earlier.cpus = 1
    machine.cpus = 4
    try keep.add(machine)
    let library = keep.library
    library.stillLife = true
    library.control = { _, _, _ in "ok" }
    let record = library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json")
    try JSONEncoder().encode(earlier).write(to: record)
    try keep.file("a.img.suspend")
    library.noteLaunch(of: machine)
    // Until the resume has shown that it works, a failed one can still offer what the record says.
    #expect(library.launchRecord(of: machine.id)?.cpus == 1)
    library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
    #expect(library.changesWaiting(machine) == false)
    #expect(await library.suspendAndWait(machine.id))
    #expect(keep.listed(machine)?.cpus == 4)
    #expect(library.launchRecord(of: machine.id)?.cpus == 4)
}
