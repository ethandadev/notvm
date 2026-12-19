import Foundation
import Testing

@testable import Notvm

@Test func tagsAreTrimmedKeptOnceAndLimited() {
    #expect(Machine.adding(tags: "  work , Testing,, ", to: nil) == ["work", "Testing"])
    #expect(Machine.adding(tags: "WORK", to: ["work"]) == ["work"])
    #expect(Machine.adding(tags: "", to: nil) == nil)
    #expect(Machine.adding(tags: String(repeating: "x", count: 60), to: nil)?.first?.count == Machine.longestTag)
    let many = (1...20).map(String.init).joined(separator: ",")
    #expect(Machine.adding(tags: many, to: nil)?.count == Machine.mostTags)
    #expect(Machine.removing(tag: "work", from: ["work"]) == nil)
    #expect(Machine.removing(tag: "a", from: ["a", "b"]) == ["b"])
}

@Test func aMachinesPageIsRememberedByItsOwnAndConsoleViewsCanBeCleared() throws {
    let store = try #require(UserDefaults(suiteName: "notvm.tests.tabs.\(UUID().uuidString)"))
    let (one, two) = (UUID(), UUID())
    #expect(MachineTab.remembered(for: one, in: store) == nil)
    MachineTab.remember(.console, for: one, in: store)
    MachineTab.remember(.snapshots, for: two, in: store)
    #expect(MachineTab.remembered(for: one, in: store) == .console)
    #expect(MachineTab.remembered(for: two, in: store) == .snapshots)

    let before = "boot\nlogin: "
    let tail = ConsoleText.tail(of: before)
    #expect(ConsoleText.visible(before, after: tail) == "")
    #expect(ConsoleText.visible(before + "root\nup\n", after: tail) == "root\nup\n")
    #expect(ConsoleText.visible("a new run\n", after: tail) == "a new run\n")
    #expect(ConsoleText.visible(before, after: "") == before)
    #expect(ConsoleText.lineCount("a\nb\n\nc") == 3)
}

@Test func theChecklistTicksFromWhatTheAppCanSee() {
    var machine = Machine(name: "Dev", system: .linux, disk: "d.img")
    var list = Checklist(machine: machine, diskUsed: 100 << 20, snapshotCount: 0)
    #expect(list.items.map(\.step) == [.install, .ssh, .snapshot] && list.done == 0 && !list.finished)
    machine.advanced.forward = "2222:22"
    list = Checklist(machine: machine, diskUsed: 5 << 30, snapshotCount: 1)
    #expect(list.finished)
    // No network, no SSH step; a Mac machine or a template has no list at all.
    machine.offline = true
    #expect(Checklist(machine: machine, diskUsed: 0, snapshotCount: 0).items.map(\.step) == [.install, .snapshot])
    #expect(Checklist(machine: Machine(name: "m", system: .macos, disk: "m.img"), diskUsed: 0, snapshotCount: 0).items.isEmpty)
    machine.template = true
    #expect(Checklist(machine: machine, diskUsed: 0, snapshotCount: 0).items.isEmpty)
}

@Test func theHealthStripNoticesOnlyWhatTheAppKnows() {
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    var facts = Health.Facts(now: now)
    #expect(Health.problems(facts).isEmpty)
    facts.macFree = 5 << 30
    #expect(Health.problems(facts) == [.macDiskLow])
    facts.diskUsed = 95 << 30
    facts.diskSize = 100 << 30
    #expect(Health.problems(facts) == [.macDiskLow, .diskFull])
    facts.newestSnapshot = now.addingTimeInterval(-40 * 86_400)
    #expect(Health.problems(facts).contains(.snapshotOld))
    facts.newestSnapshot = now.addingTimeInterval(-2 * 86_400)
    #expect(!Health.problems(facts).contains(.snapshotOld))
    facts.diskExists = false
    #expect(Health.problems(facts) == [.diskMissing])
    #expect(Health.days(since: now.addingTimeInterval(-3 * 86_400 - 60), now: now) == 3)
}

@Test func showingATabOverridesWhatTheMachineWasLeftOn() throws {
    let store = try #require(UserDefaults(suiteName: "notvm.tests.show.\(UUID().uuidString)"))
    let id = UUID()
    MachineTab.remember(.console, for: id, in: store)
    MachineTab.show(.snapshots, for: id, in: store)
    #expect(MachineTab.remembered(for: id, in: store) == .snapshots)
    #expect(store.string(forKey: "machineTab") == MachineTab.snapshots.rawValue)
}
