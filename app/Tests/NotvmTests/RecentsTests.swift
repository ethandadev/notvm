import Foundation
import Testing

@testable import Notvm

private func make(_ name: String, used: Double?) -> Machine {
    var machine = Machine(name: name, system: .linux, disk: "\(name).img")
    machine.lastStarted = used.map { Date(timeIntervalSince1970: $0) }
    return machine
}

@Test func theSelectedMachineIsFirstAndTheRestAreNewestFirst() {
    let list = [make("a", used: 1), make("b", used: 3), make("c", used: nil), make("d", used: 2), make("e", used: nil)]
    #expect(RecentMachines.order(list, selected: list[3].id).map(\.name) == ["d", "b", "a", "c", "e"])
}

@Test func withNothingSelectedEveryMachineIsStillThere() {
    let list = [make("a", used: nil), make("b", used: 5)]
    #expect(RecentMachines.order(list, selected: nil).map(\.name) == ["b", "a"])
    #expect(RecentMachines.order([], selected: nil).isEmpty)
}
