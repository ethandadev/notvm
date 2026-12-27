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
    #expect(entries[0].actions == [.showWindow, .pause, .suspend, .restart, .shutDown])
    #expect(entries[1].actions == [.resume])
    #expect(entries[2].actions.isEmpty)
    #expect(entries[3].actions == [.showWindow, .shutDown])
    #expect(DockMenu.Action.allTitles.allSatisfy { !$0.isEmpty })
}

@Test func theDockMenuPausesAndSuspendsOnlyWhatCanBeAndListsPinnedFirst() {
    var scratch = Machine(name: "Scratch", system: .linux, disk: "s.img")
    scratch.disposable = true
    var pinned = Machine(name: "Pinned", system: .linux, disk: "p.img")
    pinned.pinned = true
    let states: [String: MachineState] = ["Scratch": .running, "Pinned": .paused, "Arch Linux": .running]
    let entries = DockMenu.entries([scratch, machines[1], pinned], state: { states[$0.name] ?? .off },
                                   busy: { $0.name == "Arch Linux" })
    #expect(entries.map(\.title) == ["Pinned", "Scratch", "Arch Linux"])
    #expect(entries[0].actions == [.showWindow, .unpause, .suspend, .shutDown])
    #expect(entries[1].actions == [.showWindow, .pause, .shutDown])
    #expect(entries[0].actions.contains(.restart) == false)
    // One that is being saved is neither paused nor saved again.
    #expect(entries[2].actions == [.showWindow, .shutDown])
}

@MainActor @Test func theDockMenuMakesANewMachineAndActsOnAllOfThemWhenTwoRun() {
    let target = DockMenuTarget()
    func titles(_ entries: [DockMenu.Entry]) -> [String] {
        DockMenu.menu(for: entries, target: target).items.filter { !$0.isSeparatorItem }.map(\.title)
    }
    func entry(_ name: String, _ state: MachineState) -> DockMenu.Entry {
        let actions: [DockMenu.Action] = state == .running ? [.pause] : state == .paused ? [.unpause] : []
        return .init(id: UUID(), title: name, state: state, actions: actions)
    }
    #expect(titles([]) == ["New Machine…"])
    #expect(titles([entry("A", .running), entry("B", .off)]) == ["A", "B", "New Machine…"])
    #expect(titles([entry("A", .running), entry("B", .paused)])
        == ["A", "B", "Suspend All", "Pause All", "Shut Down All", "New Machine…"])
    #expect(titles([entry("A", .paused), entry("B", .paused)])
        == ["A", "B", "Suspend All", "Resume All", "Shut Down All", "New Machine…"])
    // Nothing to pause among them, as with two macOS machines.
    func held(_ name: String) -> DockMenu.Entry {
        .init(id: UUID(), title: name, state: .running, actions: [.showWindow])
    }
    #expect(titles([held("A"), held("B")]) == ["A", "B", "Suspend All", "Shut Down All", "New Machine…"])
}

@MainActor @Test func aMachineGivenALookHasItInTheDockMenu() {
    var looked = Machine(name: "Lab", system: .linux, disk: "lab.img")
    (looked.accent, looked.glyph) = ("teal", "flask")
    let plain = Machine(name: "Plain", system: .linux, disk: "plain.img")
    let entries = DockMenu.entries([looked, plain], state: { _ in .off }, busy: { _ in false })
    #expect(entries.map(\.symbol) == ["flask", nil])
    #expect(entries.map(\.accent) == ["teal", nil])
    let items = DockMenu.menu(for: entries, target: DockMenuTarget()).items.filter { !$0.isSeparatorItem }
    #expect(items[0].image != nil)
    #expect(items[0].image?.isTemplate == false)
    #expect(items[1].image == nil)
}

@MainActor @Test func theDockMenuSaysSuspendingWhileAMachineIsSaved() {
    let entries = DockMenu.entries([machines[1]], state: { _ in .paused }, busy: { _ in true }, suspending: { _ in true })
    let menu = DockMenu.menu(for: entries, target: DockMenuTarget())
    #expect(menu.items.first?.submenu?.items.first?.title == "Suspending…")
}

@MainActor @Test func theDockMenuOffersOnlyTheWindowOfAMachineBeingSaved() {
    let entries = DockMenu.entries([machines[1]], state: { _ in .running }, busy: { _ in true }, suspending: { _ in true })
    #expect(entries.first?.actions == [.showWindow])
}
