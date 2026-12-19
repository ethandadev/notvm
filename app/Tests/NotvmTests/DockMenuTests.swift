import Foundation
import Testing

@testable import Notvm

private let machines = [
    Machine(name: "Windows 11", system: .windows, disk: "w.img"),
    Machine(name: "Arch Linux", system: .linux, disk: "a.img"),
    Machine(name: "Café Debian", system: .linux, disk: "d.img"),
    Machine(name: "macOS Tahoe", system: .macos, disk: "m.img"),
]

@Test func theDockMenuOffersWhatCanBeDoneToEachMachine() {
    var template = Machine(name: "Base", system: .linux, disk: "b.img")
    template.template = true
    let list = machines + [template]
    let states: [String: MachineState] = ["Windows 11": .running, "Arch Linux": .suspended, "Café Debian": .off,
                                          "macOS Tahoe": .paused, "Base": .template]
    let entries = DockMenu.entries(list, state: { states[$0.name] ?? .off }, busy: { $0.name == "Café Debian" })
    #expect(entries.map(\.title) == ["Windows 11", "Arch Linux", "Café Debian", "macOS Tahoe"])
    #expect(entries[0].actions == [.showWindow, .shutDown])
    #expect(entries[1].actions == [.resume])
    #expect(entries[2].actions.isEmpty)
    #expect(entries[3].actions == [.showWindow, .shutDown])
    #expect(DockMenu.Action.allTitles.allSatisfy { !$0.isEmpty })
}
