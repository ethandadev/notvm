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
