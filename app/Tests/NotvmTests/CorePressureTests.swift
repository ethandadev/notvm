import Foundation
import Testing

@testable import Notvm

@Test func aHotMacOrOneSavingPowerIsUnderPressure() {
    typealias State = ProcessInfo.ThermalState
    #expect(!CorePressure.isUnderPressure(thermal: .nominal, lowPower: false))
    #expect(!CorePressure.isUnderPressure(thermal: .fair, lowPower: false))
    #expect(CorePressure.isUnderPressure(thermal: .serious, lowPower: false))
    #expect(CorePressure.isUnderPressure(thermal: .critical, lowPower: false))
    for thermal in [State.nominal, .fair, .serious, .critical] {
        #expect(CorePressure.isUnderPressure(thermal: thermal, lowPower: true))
    }
}

@Test func onlyAMachineThatMayBeAskedAndHasNotChosenPerformanceIsEasedOff() {
    var machine = Machine(name: "m", system: .linux, disk: "/d.img")
    #expect(CorePressure.wanted(for: machine, thermal: .serious, lowPower: false, enabled: true))
    #expect(CorePressure.wanted(for: machine, thermal: .nominal, lowPower: true, enabled: true))
    #expect(!CorePressure.wanted(for: machine, thermal: .nominal, lowPower: false, enabled: true))
    // Turned off, nothing is asked of any machine.
    #expect(!CorePressure.wanted(for: machine, thermal: .critical, lowPower: true, enabled: false))
    // The efficiency choice and the quiet one are eased as they are; the performance one is the person's word.
    machine.cores = .efficiency
    machine.background = true
    #expect(CorePressure.wanted(for: machine, thermal: .serious, lowPower: false, enabled: true))
    machine.cores = .performance
    #expect(!CorePressure.wanted(for: machine, thermal: .serious, lowPower: true, enabled: true))
    // A Mac runs on Apple's engine, which has no socket to ask.
    #expect(!CorePressure.wanted(for: Machine(name: "m", system: .macos, disk: "/d.img"), thermal: .critical, lowPower: true, enabled: true))
}

@MainActor @Test func aLibraryWithNoRunningMachinesTellsNoOne() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("ease-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.told = [UUID(): true]
    library.easeMachines(thermal: .critical, lowPower: true)
    // What was told of a machine that has stopped is forgotten, so that it is told again when it next runs.
    #expect(library.told.isEmpty)
}
