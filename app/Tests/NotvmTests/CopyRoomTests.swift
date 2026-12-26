import Foundation
import Testing

@testable import Notvm

private func volume(sparse: Bool, free: Int64?) -> DiskVolume {
    DiskVolume(name: "Stick", format: sparse ? "APFS" : "ExFAT", sparse: sparse, free: free)
}

@Test func whatDoesNotFitIsSaidWithWhatItNeeds() {
    #expect(CopyRoom.refusal(needed: 8 << 30, on: volume(sparse: false, free: 1 << 30))?.contains("8.59 GB") == true)
    #expect(CopyRoom.refusal(needed: 8 << 30, on: volume(sparse: false, free: 20 << 30)) == nil)
    #expect(CopyRoom.refusal(needed: 8 << 30, on: volume(sparse: false, free: nil)) == nil)
}

@MainActor @Test func aCopyOnAPFSAsksForNoRoomAndOneElsewhereAsksForTheWholeDisk() throws {
    let keep = try Keep("copy-room")
    let disk = try keep.file("a.img").path
    let handle = try FileHandle(forWritingTo: URL(fileURLWithPath: disk))
    try handle.truncate(atOffset: 1 << 30)
    try handle.close()
    keep.library.volumeHolding = { _ in volume(sparse: true, free: 0) }
    #expect(keep.library.whyNoRoomToCopy([disk], into: keep.folder) == nil)
    keep.library.volumeHolding = { _ in volume(sparse: false, free: 1 << 29) }
    #expect(keep.library.whyNoRoomToCopy([disk], into: keep.folder) != nil)
    // What an export writes is what the disk holds, which here is next to nothing.
    #expect(CopyRoom.bytes([disk], held: true) < 1 << 20)
}
