import Foundation
import Testing

@testable import Notvm

private func make(_ name: String, _ system: Machine.System = .linux, used: Double? = nil, pinned: Bool? = nil,
                  tags: [String]? = nil) -> Machine {
    var machine = Machine(name: name, system: system, disk: "\(name).img")
    machine.lastStarted = used.map { Date(timeIntervalSince1970: $0) }
    machine.pinned = pinned
    machine.tags = tags
    return machine
}

private let sample = [
    make("Windows 11", .windows, used: 100),
    make("Arch", .linux, used: 300),
    make("Debian", .linux),
    make("Tahoe", .macos, used: 200),
]

private func names(_ sort: OverviewSort, grouped: Bool = false, running: Set<String> = [],
                   from machines: [Machine] = sample) -> [String] {
    OverviewOrder.arrange(machines, by: sort, grouped: grouped) { machine in
        MachineState(running: running.contains(machine.name), paused: false, suspended: false, template: false)
    }.flatMap(\.machines).map(\.name)
}

@Test func theLibraryOrderIsKept() {
    #expect(names(.library) == ["Windows 11", "Arch", "Debian", "Tahoe"])
}

@Test func byNameIsAlphabetical() {
    #expect(names(.name) == ["Arch", "Debian", "Tahoe", "Windows 11"])
}

@Test func lastUsedPutsNewestFirstAndNeverUsedLast() {
    #expect(names(.lastUsed) == ["Arch", "Tahoe", "Windows 11", "Debian"])
}

@Test func runningFirstKeepsTheRestByName() {
    #expect(names(.runningFirst, running: ["Tahoe"]) == ["Tahoe", "Arch", "Debian", "Windows 11"])
}

@Test func bySystemGroupsSystemsThenNames() {
    #expect(names(.system) == ["Arch", "Debian", "Tahoe", "Windows 11"])
}

@Test func pinnedMachinesComeFirstInEveryOrder() {
    let list = sample.map { $0.name == "Debian" ? make("Debian", pinned: true) : $0 }
    #expect(names(.name, from: list).first == "Debian")
    #expect(names(.lastUsed, from: list).first == "Debian")
    #expect(names(.library, from: list) == ["Debian", "Windows 11", "Arch", "Tahoe"])
}

@Test func groupingSplitsByStateInTheOrderOfRank() {
    let groups = OverviewOrder.arrange(sample, by: .name, grouped: true) { machine in
        MachineState(running: machine.name == "Tahoe", paused: false, suspended: machine.name == "Arch", template: false)
    }
    #expect(groups.map(\.state) == [.running, .suspended, .off])
    #expect(groups.map { $0.machines.map(\.name) } == [["Tahoe"], ["Arch"], ["Debian", "Windows 11"]])
}

@Test func anUngroupedListIsOneGroupWithNoState() {
    let groups = OverviewOrder.arrange(sample, by: .name, grouped: false) { _ in .off }
    #expect(groups.count == 1)
    #expect(groups[0].state == nil)
}

@Test func theSearchFindsByTagToo() {
    let list = [make("Arch", tags: ["work"]), make("Debian")]
    let found = OverviewOrder.filter(list, query: "work") { _ in .off }
    #expect(found.map(\.name) == ["Arch"])
    #expect(OverviewOrder.filter(list, query: " ") { _ in .off }.count == 2)
    #expect(OverviewOrder.filter(list, query: "debian") { _ in .off }.map(\.name) == ["Debian"])
}
