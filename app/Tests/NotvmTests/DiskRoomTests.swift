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
    let tool = try keep.file("import", "#!/bin/sh\ncp \"$3\" \"$4\"\n")
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    keep.library.binaryOverride = tool
    // Whatever this Mac's settings say, it fits or gives way to 64 GB.
    let expected = keep.library.newDiskGigabytes
    let kept = try #require(keep.library.keep(installer: try keep.file("x.iso")))
    let trial = try #require(await keep.library.tryOut(try keep.file("y.iso")))
    let imported = try #require(await keep.library.importDisk(try keep.file("c.qcow2"), model: nil))
    for id in [kept, trial, imported] {
        #expect(keep.library.machines.first { $0.id == id }?.diskBytes == UInt64(expected) << 30)
    }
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
