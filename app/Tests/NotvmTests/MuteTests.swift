import Foundation
import Testing

@testable import Notvm

@Test func theAnswerToMuteSaysWhetherAMachineIsMuted() {
    #expect(Control.muted(in: "muted yes") == true)
    #expect(Control.muted(in: "muted no") == false)
    #expect(Control.muted(in: "unknown request") == nil)
    #expect(Control.muted(in: "this machine has no sound card") == nil)
}

@MainActor @Test func aSlowAnswerToMuteLeavesAMachineAsItWas() throws {
    let keep = try Keep("muted")
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    library.stillLife = true
    let silent = try #require(Control.Status("running 4242 \(machine.disk)"))
    var muted = silent
    muted.muted = true
    library.apply([machine.id: muted])
    library.apply([machine.id: silent])
    #expect(library.statuses[machine.id]?.muted == true)
    // Another process has not said yet.
    library.apply([machine.id: try #require(Control.Status("running 4343 \(machine.disk)"))])
    #expect(library.statuses[machine.id]?.muted == nil)
}
