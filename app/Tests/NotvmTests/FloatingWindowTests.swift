import Foundation
import Testing

@testable import Notvm

@MainActor @Test func theFloatingWindowCountsAsSeeingTheMachine() throws {
    let keep = try Keep("float")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.autoSuspend = .init(when: .unseen, minutes: 3)
    try keep.add(machine)
    let library = keep.library
    library.stillLife = true
    var shown = 0, hidden = 0, suspended = 0, visible = true
    library.showFloating = { _ in shown += 1 }
    library.hideFloating = { hidden += 1 }
    library.windowVisible = { _ in visible }
    library.autoSuspended = { _, _, _ in suspended += 1 }

    // Off: nothing to float.
    library.float(machine.id)
    #expect(library.floating == nil && shown == 0)

    library.pose(machine.id, .init(running: true, pid: 4242, usage: [Usage(cores: 0, memory: 1)]))
    var now = Date.now
    // Seen once, and then its window goes out of sight while the small one is up.
    library.watchQuiet(now: now)
    library.float(machine.id)
    #expect(library.floating == machine.id && shown == 1)
    visible = false
    for _ in 0..<600 { now += 1; library.watchQuiet(now: now) }
    #expect(suspended == 0)

    library.toggleFloating(machine.id)
    #expect(library.floating == nil && hidden == 1)
    for _ in 0..<600 { now += 1; library.watchQuiet(now: now) }
    #expect(suspended > 0)
    library.closeFloating()
    #expect(hidden == 1)
}

@MainActor @Test func oneMachineFloatsAtATimeAndAMacDoesNot() throws {
    let keep = try Keep("float-one")
    let one = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let two = try keep.add(Machine(name: "b", system: .windows, disk: try keep.file("b.img").path))
    let mac = try keep.add(Machine(name: "m", system: .macos, disk: try keep.file("m.img").path))
    let library = keep.library
    library.stillLife = true
    library.showFloating = { _ in }
    library.hideFloating = {}
    for machine in [one, two, mac] { library.pose(machine.id, .init(running: true)) }
    library.float(one.id)
    library.float(two.id)
    #expect(library.floating == two.id)
    library.float(mac.id)
    #expect(library.floating == two.id)
    #expect(Library.floatingInterval(underPressure: false) == .seconds(1))
    #expect(Library.floatingInterval(underPressure: true) == .seconds(4))
}
