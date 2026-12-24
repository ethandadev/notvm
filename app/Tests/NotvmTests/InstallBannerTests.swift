import Foundation
import Testing

@testable import Notvm

private func installing() -> Machine {
    var machine = Machine(name: "Debian", system: .linux, disk: "d.img")
    machine.installer = "/tmp/debian.iso"
    return machine
}

@Test func onlyACleanShutdownOfAnInstalledMachineIsAskedAfter() {
    var machine = installing()
    func follows(status: Int32 = 0, cut: Bool = false, suspended: Bool = false, installed: Bool = true) -> Bool {
        InstallBanner.follows(machine, status: status, cut: cut, suspended: suspended, installed: installed)
    }
    #expect(follows())
    #expect(!follows(status: 1))
    #expect(!follows(cut: true))
    #expect(!follows(suspended: true))
    #expect(!follows(installed: false))
    machine.disposable = true
    #expect(!follows())
    machine.disposable = nil
    machine.installer = nil
    #expect(!follows())
}

@Test func theQuestionIsNotShownWhileRunningOrOnceAnswered() {
    var machine = installing()
    #expect(InstallBanner.shows(.due, machine, off: true))
    #expect(InstallBanner.shows(.shown, machine, off: true))
    #expect(!InstallBanner.shows(.due, machine, off: false))
    #expect(!InstallBanner.shows(.none, machine, off: true))
    #expect(!InstallBanner.shows(.answered, machine, off: true))
    machine.installer = nil
    #expect(!InstallBanner.shows(.due, machine, off: true))
}

@MainActor @Test func aRunThatEndsCleanlyLeavesTheQuestionOnce() throws {
    let keep = try Keep("asks")
    var machine = installing()
    machine.disk = try keep.file("a.img").path
    try keep.add(machine)
    let suite = "notvm.tests.banner.\(UUID().uuidString)"
    let store = try #require(UserDefaults(suiteName: suite))
    defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
    func state() -> Int { store.integer(forKey: InstallBanner.key(machine.id)) }

    // An empty disk holds no system.
    keep.library.noteInstall(machine, status: 0, cut: false, in: store)
    #expect(state() == InstallBanner.State.none.rawValue)
    Checklist.record(machine.id, in: store)
    keep.library.noteInstall(machine, status: 1, cut: false, in: store)
    keep.library.noteInstall(machine, status: 0, cut: true, in: store)
    #expect(state() == InstallBanner.State.none.rawValue)
    keep.library.noteInstall(machine, status: 0, cut: false, in: store)
    #expect(state() == InstallBanner.State.due.rawValue)
    store.set(InstallBanner.State.answered.rawValue, forKey: InstallBanner.key(machine.id))
    keep.library.noteInstall(machine, status: 0, cut: false, in: store)
    #expect(state() == InstallBanner.State.answered.rawValue)
}

@MainActor @Test func aSuspendThatEndsARunIsNotAskedAfter() throws {
    let keep = try Keep("asks-suspend")
    var machine = installing()
    machine.disk = try keep.file("a.img").path
    try keep.add(machine)
    let suite = "notvm.tests.banner.\(UUID().uuidString)"
    let store = try #require(UserDefaults(suiteName: suite))
    defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
    Checklist.record(machine.id, in: store)
    // As a run ends the machine still counts as running, and its saved state is already written.
    keep.library.stillLife = true
    keep.library.pose(machine.id, .init(running: true))
    try Data().write(to: URL(fileURLWithPath: Library.savedState(of: machine.disk)))
    keep.library.noteInstall(machine, status: 0, cut: false, in: store)
    #expect(store.integer(forKey: InstallBanner.key(machine.id)) == InstallBanner.State.none.rawValue)
}

@MainActor @Test func anInstallerMayBeAtWorkWhileSuspendedOrWhileTheDiskIsHeld() throws {
    let keep = try Keep("at-work")
    var machine = installing()
    machine.disk = try keep.file("a.img").path
    try keep.add(machine)
    #expect(!keep.library.installerMayBeAtWork(machine))
    // Held by a machine that has not been heard from, as just after the app opens.
    let held = open(machine.disk, O_RDONLY)
    defer { close(held) }
    #expect(flock(held, LOCK_EX | LOCK_NB) == 0)
    #expect(keep.library.installerMayBeAtWork(machine))
    #expect(flock(held, LOCK_UN) == 0)
    try Data().write(to: URL(fileURLWithPath: Library.savedState(of: machine.disk)))
    #expect(keep.library.installerMayBeAtWork(machine))
}

@Test func aMachineWithASnapshotIsNotAskedForAFirstOne() {
    #expect(InstallBanner.advice(snapshots: false) == "Take a first snapshot, then eject the installer.")
    #expect(!InstallBanner.advice(snapshots: true).contains("snapshot"))
}
