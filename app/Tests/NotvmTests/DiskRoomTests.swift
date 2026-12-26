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
