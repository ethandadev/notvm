import Foundation
import Testing

@testable import Notvm

private func monitors(_ machine: Machine) -> String? {
    let args = machine.arguments(firmware: "/fw", capture: "/cap")
    return args.firstIndex(of: "--monitors").map { args[$0 + 1] }
}

@Test func monitorsAreAskedForOnlyWithTheGraphicsCardAndOnlyMoreThanOne() {
    var machine = Machine(name: "a", system: .linux, disk: "/a.img")
    #expect(monitors(machine) == nil && machine.monitorCount == 1)
    machine.monitors = 1
    #expect(monitors(machine) == nil)
    machine.monitors = 3
    #expect(monitors(machine) == "3" && machine.monitorCount == 3)
    machine.system = .custom
    #expect(monitors(machine) == "3")
    // More than `notvm` takes would stop the machine from starting.
    machine.monitors = 9
    #expect(monitors(machine) == "4")
    machine.graphics = false
    #expect(monitors(machine) == nil && machine.monitorCount == 1)
    machine.graphics = true
    machine.system = .windows
    #expect(monitors(machine) == nil && machine.monitorCount == 1)
}

@Test func anImportedMachineKeepsItsMonitorsWithinWhatThereAre() {
    var machine = Machine(name: "a", system: .linux, disk: "/a.img")
    #expect(machine.imported().monitors == nil)
    machine.monitors = 400
    #expect(machine.imported().monitors == Machine.mostMonitors)
}

