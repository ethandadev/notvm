import Foundation
import Testing

@testable import Notvm

/// Drives without sparse files (ExFAT, HFS+), where a disk takes its whole size at once.

private func stick(free gigabytes: Int64) -> DiskVolume {
    DiskVolume(name: "Stick", format: "ExFAT", sparse: false, free: gigabytes << 30)
}

@Test func theDefaultSizeIsWhatEarlierVersionsMadeOrWhatFits() {
    func size(_ setting: Int, chosen: Bool, free: Int64) -> Int {
        DiskVolume.defaultGigabytes(setting: setting, chosen: chosen, on: stick(free: free))
    }
    #expect(size(500, chosen: false, free: 900) == 64)
    #expect(size(500, chosen: false, free: 60) == 48)
    #expect(size(500, chosen: false, free: 33) == 16)
    #expect(size(500, chosen: false, free: 1) == 16)
    #expect(size(256, chosen: true, free: 300) == 256)
    #expect(size(32, chosen: true, free: 900) == 32)
    #expect(size(512, chosen: true, free: 300) == 64)
    #expect(size(128, chosen: true, free: 40) == 32)
    let apfs = DiskVolume(name: "Mac", format: "APFS", sparse: true, free: 1 << 30)
    #expect(DiskVolume.defaultGigabytes(setting: 500, chosen: false, on: apfs) == 500)
}

@Test func theStartupDiskHasSparseFilesAndRoom() {
    let volume = DiskVolume.holding(FileManager.default.temporaryDirectory.appendingPathComponent("not-made/yet"))
    #expect(volume.sparse)
    #expect((volume.free ?? 0) > 0)
    #expect(!volume.name.isEmpty)
}

@MainActor private func onStick(_ keep: Keep, free gigabytes: Int64 = 200) {
    let volume = stick(free: gigabytes)
    keep.library.volumeHolding = { _ in volume }
}

@MainActor @Test func aKeptImageATrialAndAnImportGetTheSizeThatFits() async throws {
    let keep = try Keep("room-default")
    onStick(keep)
    keep.library.launch = { _, _ in true }
    let tool = try keep.file("import", "#!/bin/sh\n[ \"$2\" = needs ] && exit 0\ncp \"$3\" \"$4\"\n")
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    keep.library.binaryOverride = tool
    // Whatever this Mac's settings say, it fits or gives way to 64 GB.
    let expected = keep.library.newDiskGigabytes
    let kept = try #require(keep.library.keep(installer: try keep.file("x.iso")))
    // Its room is counted as taken until it is made, so what the next two get would depend on how far it had come.
    #expect(await keep.library.diskMade(kept))
    let trial = try #require(await keep.library.tryOut(try keep.file("y.iso")))
    let imported = try #require(await keep.library.importDisk(try keep.file("c.qcow2"), model: nil))
    for id in [kept, imported] {
        #expect(keep.library.machines.first { $0.id == id }?.diskBytes == UInt64(expected) << 30)
    }
    // It runs on a copy, which takes as much again.
    #expect(keep.library.machines.first { $0.id == trial }?.diskBytes == 16 << 30)
}

@MainActor @Test func aTrialIsNotBegunWithoutRoomForTheCopyItRunsOn() async throws {
    let keep = try Keep("room-twice")
    keep.library.launch = { _, _ in true }
    onStick(keep, free: 31)
    #expect(await keep.library.tryOut(try keep.file("x.iso")) == nil)
    #expect(keep.library.problem?.contains("32 GB") == true)
    #expect(keep.library.machines.isEmpty && keep.inDisks.isEmpty)
    onStick(keep, free: 32)
    #expect(await keep.library.tryOut(try keep.file("x.iso")) != nil)
}

/// What does not fit is the disk and what goes with it, and a trial has no size to pick.
@MainActor @Test func aRefusalForMoreThanTheDiskSaysHowMuchInAll() async throws {
    let keep = try Keep("room-said")
    onStick(keep, free: 34)
    let image = try keep.file("x.img")
    let file = try FileHandle(forWritingTo: image)
    try file.truncate(atOffset: 4 << 30)
    try file.close()
    #expect(await keep.library.tryOut(image) == nil)
    let said = try #require(keep.library.problem)
    for part in ["16 GB", "36 GB", "34 GB", "Stick", "ExFAT"] { #expect(said.contains(part), "\(said)") }
    #expect(!said.contains("smaller size") && !said.contains("32 GB disk"), "\(said)")
}

@MainActor @Test func aSizeThatCannotFitIsSaidBeforeAnythingIsMade() async throws {
    let keep = try Keep("room-none")
    onStick(keep, free: 40)
    #expect(keep.library.create(name: "m", system: .linux, gigabytes: 64, installer: nil, model: nil) == nil)
    let said = try #require(keep.library.problem)
    for part in ["64 GB", "Stick", "40 GB", "ExFAT", "whole disk at once"] { #expect(said.contains(part), "\(said)") }
    #expect(keep.library.machines.isEmpty && keep.inDisks.isEmpty)

    keep.library.problem = nil
    let image = try keep.file("c.qcow2")
    #expect(await keep.library.importDisk(image, gigabytes: 64, model: nil) == nil)
    #expect(keep.library.problem?.contains("Stick") == true)
    #expect(keep.library.machines.isEmpty && keep.inDisks.isEmpty)

    // Not even the smallest.
    onStick(keep, free: 3)
    keep.library.problem = nil
    #expect(await keep.library.tryOut(try keep.file("x.img")) == nil)
    #expect(keep.library.problem?.contains("Stick") == true)
    #expect(keep.library.machines.isEmpty && keep.inDisks.isEmpty)
    #expect((try? FileManager.default.contentsOfDirectory(atPath: keep.library.throwaways.path)) ?? [] == [])
}

private func size(_ path: String) -> Int64? { DiskSpace(path)?.size }

@MainActor @Test func aDiskSetAsideWholeIsMadeAwayFromTheMainThread() async throws {
    let keep = try Keep("room-slow")
    onStick(keep)
    keep.library.lengthenDisk = { url, bytes, sparse in
        #expect(!Thread.isMainThread && !sparse)
        try DiskVolume.lengthen(url, to: bytes, sparse: true)
    }
    let id = try #require(keep.library.create(name: "m", system: .linux, gigabytes: 64, installer: nil, model: nil))
    let machine = try #require(keep.library.machines.first { $0.id == id })
    #expect(keep.library.activity[id] != nil)
    #expect(!keep.library.start(machine))
    #expect(await keep.library.diskMade(id))
    #expect(keep.library.activity[id] == nil)
    #expect(size(machine.disk) == 64 << 30)
}

@MainActor @Test func aDiskThatCannotBeFinishedLeavesNothing() async throws {
    let keep = try Keep("room-fail")
    onStick(keep)
    keep.library.launch = { _, _ in
        Issue.record("started without a disk")
        return false
    }
    keep.library.lengthenDisk = { _, _, _ in throw CocoaError(.fileWriteOutOfSpace) }
    let id = try #require(keep.library.create(name: "m", system: .linux, gigabytes: 64, installer: nil, model: nil))
    #expect(!(await keep.library.diskMade(id)))
    #expect(keep.library.problem?.contains("Stick") == true)
    #expect(keep.library.machines.isEmpty && keep.inDisks.isEmpty)

    keep.library.problem = nil
    #expect(await keep.library.tryOut(try keep.file("x.img")) == nil)
    #expect(keep.library.problem?.contains("Stick") == true)
    #expect(keep.library.machines.isEmpty && keep.inDisks.isEmpty)
    #expect((try? FileManager.default.contentsOfDirectory(atPath: keep.library.throwaways.path)) ?? [] == [])
}

/// A disk that is still being made has not taken its room yet, and is not to be counted as free for another.
@MainActor @Test func theRoomOfADiskStillBeingMadeIsNotOfferedAgain() async throws {
    let keep = try Keep("room-two")
    onStick(keep, free: 100)
    keep.library.lengthenDisk = { url, bytes, _ in try DiskVolume.lengthen(url, to: bytes, sparse: true) }
    let first = try #require(keep.library.create(name: "a", system: .linux, gigabytes: 64, installer: nil, model: nil))
    // Before the first has been begun.
    #expect(keep.library.create(name: "b", system: .linux, gigabytes: 64, installer: nil, model: nil) == nil)
    #expect(keep.library.problem?.contains("36 GB") == true)
    #expect(keep.library.machines.count == 1 && keep.inDisks.count == 1)
    #expect(await keep.library.diskMade(first))
    // Once it is there, the drive's own figure counts it.
    #expect(keep.library.diskVolume.free == 100 << 30)
}

/// Runs `checks` on the main thread, from inside `lengthenDisk`: the disk is still being made while they run.
///
/// The making must not be held up until the test says so. It is on one of the few threads that all of Swift's tasks
/// share, and a test that has waited for anything needs one of those to go on: with none left, it never says so.
private func whileBeingMade(_ checks: @MainActor () throws -> Void) rethrows {
    try DispatchQueue.main.sync { try MainActor.assumeIsolated(checks) }
}

@MainActor @Test func aTrialStartsOnceItsDiskIsThereAndIsNotSweptBefore() async throws {
    let keep = try Keep("room-trial")
    onStick(keep)
    var started: [Machine] = []
    keep.library.launch = {
        started.append($1)
        return true
    }
    // Looked at while the disk is being made, and judged below, where a failure counts for this test.
    var meanwhile: (throwaway: Bool?, started: Int)?
    keep.library.lengthenDisk = { url, bytes, _ in
        whileBeingMade {
            for _ in 0..<20 { keep.library.sweepThrowaways(alive: []) }
            meanwhile = (keep.library.machines.first?.isThrowaway, started.count)
        }
        try DiskVolume.lengthen(url, to: bytes, sparse: true)
    }
    let image = try keep.file("x.iso")
    let id = try #require(await keep.library.tryOut(image))
    let seen = try #require(meanwhile)
    #expect(seen.throwaway == true)
    #expect(seen.started == 0)
    #expect(started.map(\.id) == [id])
    #expect(keep.library.machines.first?.trialDiskMade != nil)
}

/// The app ended while the disk was being made, and by then it takes room: nothing was ever started on it.
@MainActor @Test func aTrialWhoseDiskWasNeverFinishedIsThrownAway() async throws {
    let keep = try Keep("room-quit")
    onStick(keep)
    keep.library.launch = { _, _ in true }
    var meanwhile: (untouched: Bool, onceWritten: Bool, gone: Bool)?
    keep.library.lengthenDisk = { url, bytes, _ in
        // Room is taken, as it is where the whole of a file is set aside.
        try DiskVolume.lengthen(url, to: bytes, sparse: false)
        try whileBeingMade {
            let machine = try #require(keep.library.machines.first)

            // The next launch of the app.
            setenv("NOTVM_LIBRARY", keep.library.folder.path, 1)
            let next = Library()
            let listed = try #require(next.machines.first)
            let untouched = next.isUntouchedTrial(listed)
            // Not once something is on the disk, as after a run that left no record: it may be a system.
            let file = try FileHandle(forWritingTo: URL(fileURLWithPath: machine.disk))
            try file.seek(toOffset: 512)
            try file.write(contentsOf: Data("EFI PART".utf8))
            try file.close()
            let onceWritten = next.isUntouchedTrial(listed)
            try FileHandle(forWritingTo: URL(fileURLWithPath: machine.disk)).write(contentsOf: Data(count: 1024))
            for _ in 0..<12 { next.sweepThrowaways(alive: []) }
            meanwhile = (untouched, onceWritten,
                         next.machines.isEmpty && !FileManager.default.fileExists(atPath: machine.disk))
        }
    }
    let image = try keep.file("x.iso")
    _ = await keep.library.tryOut(image)
    let seen = try #require(meanwhile)
    #expect(seen.untouched)
    #expect(!seen.onceWritten)
    #expect(seen.gone)
}

@Test func aDiskOnADriveWithoutSparseFilesEndsInAWrittenByte() throws {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: file) }
    try Data().write(to: file)
    try DiskVolume.lengthen(file, to: 1 << 30, sparse: false)
    var found = stat()
    #expect(stat(file.path, &found) == 0 && found.st_size == 1 << 30)
    // Written, so ExFAT has filled all that is before it: here, at least the last block is there.
    #expect(found.st_blocks > 0)
}

@MainActor @Test func aDiskMadeBiggerWithoutSparseFilesIsNotMadeSoOnTheMainThread() async throws {
    let keep = try Keep("room-grow")
    let id = try #require(keep.library.create(name: "m", system: .linux, gigabytes: 16, installer: nil, model: nil))
    let machine = try #require(keep.library.machines.first { $0.id == id })
    onStick(keep, free: 100)
    keep.library.lengthenDisk = { url, bytes, sparse in
        #expect(!Thread.isMainThread && !sparse)
        try DiskVolume.lengthen(url, to: bytes, sparse: true)
    }
    let growing = try #require(keep.library.grow(machine, toGigabytes: 64))
    #expect(keep.library.activity[id] != nil)
    await growing.value
    #expect(keep.library.activity[id] == nil)
    #expect(size(machine.disk) == 64 << 30)
    #expect(keep.listed(machine)?.diskGrown == 64 << 30)

    // One that does not work leaves the disk and its record as they were.
    keep.library.lengthenDisk = { _, _, _ in throw CocoaError(.fileWriteOutOfSpace) }
    await keep.library.grow(machine, toGigabytes: 128)?.value
    #expect(keep.library.problem?.contains("Stick") == true)
    #expect(size(machine.disk) == 64 << 30)
    #expect(keep.listed(machine)?.diskGrown == 64 << 30)

    // One that cannot fit is not begun.
    keep.library.problem = nil
    #expect(keep.library.grow(machine, toGigabytes: 512) == nil)
    #expect(keep.library.problem?.contains("512 GB") == true)
    #expect(size(machine.disk) == 64 << 30)
}

@MainActor @Test func anImportedDiskIsMadeLongerAwayFromTheMainThread() async throws {
    let keep = try Keep("room-import")
    onStick(keep)
    let tool = try keep.file("import", "#!/bin/sh\n[ \"$2\" = needs ] && exit 0\ncp \"$3\" \"$4\"\n")
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    keep.library.binaryOverride = tool
    keep.library.lengthenDisk = { url, bytes, sparse in
        #expect(!Thread.isMainThread && !sparse)
        try DiskVolume.lengthen(url, to: bytes, sparse: true)
    }
    let id = try #require(await keep.library.importDisk(try keep.file("c.qcow2"), gigabytes: 32, model: nil))
    let machine = try #require(keep.library.machines.first { $0.id == id })
    #expect(machine.diskBytes == 32 << 30 && size(machine.disk) == 32 << 30)

    keep.library.lengthenDisk = { _, _, _ in throw CocoaError(.fileWriteOutOfSpace) }
    let second = try #require(await keep.library.importDisk(try keep.file("d.qcow2"), gigabytes: 32, model: nil))
    let short = try #require(keep.library.machines.first { $0.id == second })
    #expect(short.diskBytes == nil && size(short.disk) == 4)
    #expect(keep.library.problem?.contains("Stick") == true)
}

/// As 0.9.0 took it in: at its own length, with nothing said of its size.
@MainActor @Test func aSmallImageIsImportedWithoutRoomForTheSmallestNewDisk() async throws {
    let keep = try Keep("room-small")
    onStick(keep, free: 6)
    let tool = try keep.file("import", "#!/bin/sh\n[ \"$2\" = needs ] && exit 0\ncp \"$3\" \"$4\"\n")
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    keep.library.binaryOverride = tool
    keep.library.lengthenDisk = { _, _, _ in Issue.record("made longer without room") }
    let id = try #require(await keep.library.importDisk(try keep.file("c.qcow2"), model: nil))
    let machine = try #require(keep.library.machines.first { $0.id == id })
    #expect(machine.diskBytes == nil && size(machine.disk) == 4)
    #expect(keep.library.problem == nil)

    // One that does not fit after all leaves nothing of it behind.
    try Data("#!/bin/sh\n[ \"$2\" = needs ] && exit 0\necho part > \"$4\"\necho 'notvm: no space left' >&2\nexit 1\n".utf8).write(to: tool)
    #expect(await keep.library.importDisk(try keep.file("d.qcow2"), model: nil) == nil)
    #expect(keep.library.problem != nil && keep.inDisks.count == 1)
}

@MainActor @Test func anExportedMachineThatCannotFitIsNotUnpacked() async throws {
    let keep = try Keep("room-archive")
    let id = try #require(keep.library.create(name: "m", system: .linux, gigabytes: 32, installer: nil, model: nil))
    let machine = try #require(keep.library.machines.first { $0.id == id })
    let file = keep.folder.appendingPathComponent("m.notvm")
    #expect(await keep.library.export(machine, to: file))
    onStick(keep, free: 16)
    #expect(await keep.library.importMachine(from: file) == nil)
    let said = try #require(keep.library.problem)
    for part in ["m.notvm", "33 GB", "Stick", "16 GB", "ExFAT", "whole disk at once"] { #expect(said.contains(part), "\(said)") }
    #expect(keep.library.machines.count == 1 && keep.inDisks.count == 1)

    onStick(keep, free: 40)
    keep.library.problem = nil
    #expect(await keep.library.importMachine(from: file) != nil)
}

@MainActor @Test func aDriveThatHoldsNoFileThatLargeIsSaidSo() throws {
    let keep = try Keep("room-fat")
    let volume = DiskVolume(
        name: "Stick", format: "MS-DOS (FAT32)", sparse: false, free: 200 << 30, largest: 4_294_967_295)
    keep.library.volumeHolding = { _ in volume }
    #expect(keep.library.create(name: "m", system: .linux, gigabytes: 16, installer: nil, model: nil) == nil)
    let said = try #require(keep.library.problem)
    for part in ["16 GB", "Stick", "FAT32", "4 GB"] { #expect(said.contains(part), "\(said)") }
    #expect(keep.library.machines.isEmpty && keep.inDisks.isEmpty)
}

/// On any volume but the startup one macOS answers 0 to the first question, whatever is free.
@MainActor @Test func theRoomOnAnExternalDriveIsNotNone() {
    #expect(Health.macFree(important: 0, plain: 30 << 30) == 30 << 30)
    #expect(Health.macFree(important: 40 << 30, plain: 30 << 30) == 40 << 30)
    #expect(Health.macFree(important: nil, plain: nil) == nil)
}

// In the suite of the app's own snapshots, which switches them off and on for the whole process: run beside it, this
// could find them off.
extension AutoSnapshotTests {
    /// The snapshot taken first is a whole second copy there, and is not to use up the room the grow needs.
    @MainActor @Test func aDiskIsNotSnapshottedWithoutRoomForTheGrowAfterIt() async throws {
        let keep = try Keep("room-grow-snapshot")
        let id = try #require(keep.library.create(name: "m", system: .linux, gigabytes: 16, installer: nil, model: nil))
        let machine = try #require(keep.library.machines.first { $0.id == id })
        let tool = try keep.file("snapshot", "#!/bin/sh\n[ \"$3\" = save ] && touch \"$0.saved\"\nexit 0\n")
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        keep.library.binaryOverride = tool
        keep.library.lengthenDisk = { url, bytes, _ in try DiskVolume.lengthen(url, to: bytes, sparse: true) }
        func snapshotTaken() -> Bool { FileManager.default.fileExists(atPath: tool.path + ".saved") }

        // Room for the 16 GB more, and not for the 16 GB of the snapshot with them.
        onStick(keep, free: 20)
        await keep.library.growSafely(machine, toGigabytes: 32)
        let said = try #require(keep.library.problem)
        for part in ["32 GB", "Stick", "20 GB", "snapshot", "Settings"] { #expect(said.contains(part), "\(said)") }
        #expect(!snapshotTaken() && size(machine.disk) == 16 << 30)

        // A size that could never fit costs no snapshot either.
        keep.library.problem = nil
        await keep.library.growSafely(machine, toGigabytes: 512)
        #expect(keep.library.problem?.contains("512 GB") == true)
        #expect(!snapshotTaken())

        onStick(keep, free: 32)
        keep.library.problem = nil
        await keep.library.growSafely(machine, toGigabytes: 32)
        #expect(keep.library.problem == nil)
        #expect(snapshotTaken() && size(machine.disk) == 32 << 30)
    }
}
