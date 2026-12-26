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

@Test func aTabComesInFromTheSideItLiesOn() {
    #expect(MachineTab.snapshots.isAfter(.general))
    #expect(!MachineTab.general.isAfter(.snapshots))
    // In a macOS machine's shorter row too, which keeps the same order.
    #expect(MachineTab.console.isAfter(.display))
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

@Test func theChecklistIsFinishedWithoutSSH() {
    let machine = Machine(name: "Dev", system: .linux, disk: "d.img")
    let list = Checklist(machine: machine, diskUsed: 5 << 30, snapshotCount: 1)
    #expect(list.items.map(\.step) == [.install, .ssh, .snapshot])
    #expect(list.finished && list.done == 2 && list.count == 3)
    #expect(!Checklist(machine: machine, diskUsed: 5 << 30, snapshotCount: 0).finished)
}

/// Two ticks out of three read "1 of 2 done" while SSH was left out of the count.
@Test func theChecklistCountsTheStepsItShows() {
    var machine = Machine(name: "Dev", system: .linux, disk: "d.img")
    machine.advanced.forward = "2222:22"
    let list = Checklist(machine: machine, diskUsed: 5 << 30, snapshotCount: 0)
    #expect(list.items.filter(\.done).count == 2 && list.done == 2 && list.count == 3 && !list.finished)
}

@Test func aRecordedInstallStaysTicked() throws {
    let suite = "notvm.tests.checklist.\(UUID().uuidString)"
    let store = try #require(UserDefaults(suiteName: suite))
    defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
    var machine = Machine(name: "Dev", system: .linux, disk: "d.img")
    machine.installer = nil
    #expect(!Checklist.recorded(machine.id, in: store))
    Checklist.record(machine.id, in: store)
    #expect(Checklist.recorded(machine.id, in: store))
    let list = Checklist(machine: machine, diskUsed: 0, snapshotCount: 0,
                         recorded: Checklist.recorded(machine.id, in: store))
    #expect(list.items.first?.done == true && list.done == 1)
}

@Test func aSmallSystemCountsAsInstalledSoonerAndOnlyWhileOff() {
    var machine = Machine(name: "Dev", system: .linux, disk: "d.img")
    func done(_ installer: String?, _ used: Int64, running: Bool = false) -> Bool {
        machine.installer = installer
        return Checklist.installed(machine, diskUsed: used, running: running)
    }
    let alpine = "/tmp/alpine-standard-3.22.1-aarch64.iso", openbsd = "/tmp/miniroot78.img"
    #expect(done(alpine, 160 << 20) && !done(alpine, 140 << 20) && !done(alpine, 160 << 20, running: true))
    #expect(done(openbsd, 510 << 20) && !done(openbsd, 490 << 20) && !done(openbsd, 510 << 20, running: true))
    #expect(!done("/tmp/debian-13.2.0-arm64-netinst.iso", 510 << 20) && !done(nil, 510 << 20))
    #expect(done(nil, 2 << 30, running: true))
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

@Test func aBannerOffersItsFixAndNeverOneThatWouldTurnAMachineOff() {
    func fix(_ kind: Health.Kind, running: Bool = false, suspended: Bool = false, busy: Bool = false) -> Health.Fix? {
        Health.fix(kind, running: running, suspended: suspended, busy: busy)
    }
    #expect(fix(.diskFull) == Health.Fix(title: "Make Bigger…", refused: nil))
    #expect(fix(.snapshotOld) == Health.Fix(title: "Take Snapshot", refused: nil))
    #expect(fix(.diskFull, running: true)?.refused == "Shut the machine down first.")
    #expect(fix(.snapshotOld, running: true)?.refused == "Shut the machine down first.")
    #expect(fix(.snapshotOld, busy: true)?.refused == "Wait until the machine’s disk is free.")
    // A suspended machine's disk can be snapshotted, not grown.
    #expect(fix(.snapshotOld, suspended: true)?.refused == nil)
    #expect(fix(.diskFull, suspended: true)?.refused != nil)
    #expect(fix(.macDiskLow) == nil)
    #expect(fix(.diskMissing) == nil)
}

/// The page's banners measure the disk again when this says so: "almost full" must go once the disk is made bigger.
@MainActor @Test func makingADiskBiggerTellsThePage() throws {
    let keep = try Keep("grown")
    let machine = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    let before = keep.library.stateRevision
    keep.library.grow(machine, toGigabytes: 1)
    #expect(keep.library.problem == nil)
    #expect(keep.library.stateRevision > before)
}
