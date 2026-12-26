import Foundation
import Testing

@testable import Notvm

/// Which files the storage page offers to put in the Trash.

/// Long enough from now that what a test has just made has settled.
private let later = Date.now.addingTimeInterval(StorageSurvey.settled * 2)

@MainActor private func survey(_ keep: Keep, now: Date = later) -> StorageSurvey {
    StorageSurvey.take(keep.library.storageClaims, now: now)
}

@MainActor private func kept(_ keep: Keep, _ name: String, now: Date = later) throws -> StorageSurvey.Kept? {
    try #require(survey(keep, now: now).items.first { $0.name == name }).kept
}

/// The header of an image of notvm's own that sits on `backing`, as `image.rs` writes it.
private func image(on backing: String) -> Data {
    var header = Data("NOTVMDSK".utf8)
    header.append(Data(count: 32))
    var length = UInt32(backing.utf8.count).littleEndian
    withUnsafeBytes(of: &length) { header.append(contentsOf: $0) }
    header.append(Data(backing.utf8))
    return header
}

@MainActor private func keepWithList(_ name: String) throws -> Keep {
    let keep = try Keep(name)
    keep.library.save()
    return keep
}

@MainActor @Test func aDiskNoMachineListsGoesToTheTrashWithWhatIsBesideIt() throws {
    let keep = try keepWithList("spare")
    let disk = try keep.file("old.img", in: keep.disks)
    try keep.file("old.img.nvram", in: keep.disks)
    let mine = try keep.file("mine.img", in: keep.disks)
    try keep.add(Machine(name: "Mine", system: .linux, disk: mine.path))
    let found = survey(keep)
    #expect(found.items.map(\.name) == ["old.img"])
    #expect(found.items[0].kept == nil)
    #expect(found.machines.map(\.name) == ["Mine"])
    #expect(keep.library.trashSpare(found.items[0], now: later))
    #expect(!FileManager.default.fileExists(atPath: disk.path))
    #expect(!FileManager.default.fileExists(atPath: disk.path + ".nvram"))
    #expect(FileManager.default.fileExists(atPath: mine.path))
}

@MainActor @Test func aDiskWithAnotherOnTopOfItStays() throws {
    let keep = try keepWithList("chain")
    try keep.file("base.img", in: keep.disks)
    let top = keep.disks.appendingPathComponent("top.ndisk")
    try image(on: "base.img").write(to: top)
    try keep.add(Machine(name: "Top", system: .linux, disk: top.path))
    #expect(try kept(keep, "base.img") == .under)

    // By a whole path, from a snapshot's copy of a disk that is no longer on it.
    try keep.file("older.img", in: keep.disks)
    let snapshots = URL(fileURLWithPath: top.path + ".snapshots")
    try FileManager.default.createDirectory(at: snapshots, withIntermediateDirectories: true)
    try image(on: keep.disks.appendingPathComponent("older.img").path)
        .write(to: snapshots.appendingPathComponent("before"))
    #expect(try kept(keep, "older.img") == .under)

    // And by a name from the snapshot's disk's folder.
    try keep.file("oldest.img", in: keep.disks)
    try image(on: "oldest.img").write(to: snapshots.appendingPathComponent("first"))
    #expect(try kept(keep, "oldest.img") == .under)
}

@MainActor @Test func aDiskWhoseSnapshotIsNeededStays() throws {
    let keep = try keepWithList("snapshot chain")
    try keep.file("base.img", in: keep.disks)
    try keep.file("held.img", in: keep.disks)
    for name in ["base.img", "held.img"] {
        try FileManager.default.createDirectory(
            at: keep.disks.appendingPathComponent(name + ".snapshots"), withIntermediateDirectories: true)
    }
    try keep.file("Clean", in: keep.disks.appendingPathComponent("base.img.snapshots"))
    let own = try keep.file("Clean", in: keep.disks.appendingPathComponent("held.img.snapshots"))
    let top = keep.disks.appendingPathComponent("top.ndisk")
    try image(on: "base.img.snapshots/Clean").write(to: top)
    try keep.add(Machine(name: "Top", system: .linux, disk: top.path))
    try keep.add(Machine(name: "Own", system: .linux, disk: own.path))
    #expect(try kept(keep, "base.img") == .under)
    #expect(try kept(keep, "held.img") == .used("Own"))
}

@MainActor @Test func nothingBeingCopiedOrJustWrittenIsOffered() throws {
    let keep = try keepWithList("copying")
    let copy = try keep.file("coming.img", in: keep.disks)
    let staging = keep.disks.appendingPathComponent(".import-1")
    try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
    try keep.file("disk.img", in: staging)

    let incoming = keep.disks.appendingPathComponent(".incoming-1")
    try FileManager.default.createDirectory(at: incoming, withIntermediateDirectories: true)
    try keep.file("disk", in: incoming)

    #expect(try kept(keep, "coming.img", now: .now) == .recent)
    #expect(try kept(keep, ".incoming-1", now: .now) == .recent)
    #expect(try kept(keep, ".incoming-1") == nil)
    #expect(try kept(keep, ".import-1", now: .now) == .recent)

    keep.library.beginWorking("Copying…")
    #expect(try kept(keep, "coming.img") == .busy)
    let item = try #require(survey(keep).items.first { $0.name == "coming.img" })
    #expect(!keep.library.trashSpare(item, now: later))
    #expect(FileManager.default.fileExists(atPath: copy.path))
    keep.library.finished("Copying…")

    // A program that writes holds its lock.
    let descriptor = open(staging.appendingPathComponent("disk.img").path, O_RDWR)
    #expect(flock(descriptor, LOCK_EX | LOCK_NB) == 0)
    #expect(try kept(keep, ".import-1") == .inUse)
    close(descriptor)
    #expect(try kept(keep, ".import-1") == nil)

    // One that only reads, as from a disc or the image underneath another, holds a shared one.
    let reading = open(copy.path, O_RDONLY)
    #expect(flock(reading, LOCK_SH | LOCK_NB) == 0)
    #expect(try kept(keep, "coming.img") == .inUse)
    close(reading)
}

@MainActor @Test func aRemovedMachineAndALastRunKeepTheirDisks() throws {
    let keep = try keepWithList("undo")
    let disk = try keep.file("back.img", in: keep.disks)
    let machine = try keep.add(Machine(name: "Back", system: .linux, disk: disk.path))
    #expect(keep.library.removeKeepingDisk(machine.id) != nil)
    #expect(try kept(keep, "back.img") == .removed("Back"))

    let second = try keep.file("stick.img", in: keep.disks)
    var started = Machine(name: "Run", system: .linux, disk: "/nowhere/a.img")
    started.secondDisk = second.path
    try JSONEncoder().encode(started)
        .write(to: keep.library.folder.appendingPathComponent("\(started.id.uuidString).launched.json"))
    #expect(try kept(keep, "stick.img") == .lastRun)
}

@MainActor @Test func aListThatCannotBeReadLeavesEveryDisk() throws {
    let keep = try keepWithList("doubt")
    try keep.file("any.img", in: keep.disks)
    let installers = keep.library.installers
    try FileManager.default.createDirectory(at: installers, withIntermediateDirectories: true)
    try keep.file("linux.iso", in: installers)
    let throwaways = keep.library.folder.appendingPathComponent("Throwaways")
    try FileManager.default.createDirectory(at: throwaways, withIntermediateDirectories: true)
    try keep.file("stick.img", in: throwaways)
    #expect(try kept(keep, "stick.img") == nil)
    #expect(try kept(keep, "any.img") == nil)
    let aside = try keep.file("machines-unreadable-1.json", "[", in: keep.library.folder)
    #expect(try kept(keep, "any.img") == .unsure)
    #expect(survey(keep).doubt?.hasSuffix("machines-unreadable-1.json") == true)
    #expect(try kept(keep, "linux.iso") == nil)
    #expect(try kept(keep, "stick.img") == .unsure)
    try FileManager.default.removeItem(at: aside)
    try keep.file("machines.json", "not a list", in: keep.library.folder)
    #expect(try kept(keep, "any.img") == .unsure)
}

@MainActor @Test func anInstallerAMachineUsesAndALinkStay() throws {
    let keep = try keepWithList("installers")
    let installers = keep.library.installers
    try FileManager.default.createDirectory(at: installers, withIntermediateDirectories: true)
    let used = try keep.file("used.iso", in: installers)
    let typed = try keep.file("typed.iso", in: installers)
    var machine = Machine(name: "M", system: .linux, disk: "/nowhere/a.img")
    machine.installer = used.path
    machine.advanced.options = "--usb-image \(typed.path) --no-net"
    try keep.add(machine)
    let elsewhere = try keep.file("real.img")
    try FileManager.default.createSymbolicLink(
        at: keep.disks.appendingPathComponent("link.img"), withDestinationURL: elsewhere)
    #expect(try kept(keep, "used.iso") == .used("M"))
    #expect(try kept(keep, "typed.iso") == .used("M"))
    #expect(try kept(keep, "link.img") == .linked)
}
