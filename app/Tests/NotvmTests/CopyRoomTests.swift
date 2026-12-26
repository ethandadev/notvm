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
    // From another volume, APFS shares nothing and the copy is written out.
    #expect(keep.library.whyNoRoomToCopy([disk], into: keep.folder) { $0 == keep.folder.path ? 1 : 2 } != nil)
    keep.library.volumeHolding = { _ in volume(sparse: false, free: 1 << 29) }
    #expect(keep.library.whyNoRoomToCopy([disk], into: keep.folder) != nil)
    // What an export writes is what the disk holds, which here is next to nothing.
    #expect(CopyRoom.bytes([disk], held: true) < 1 << 20)
}

@MainActor @Test func anExportThatDoesNotFitIsNotBegunOnAnyFileSystem() async throws {
    let keep = try Keep("export-room")
    let machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    try keep.add(machine)
    keep.library.volumeHolding = { _ in volume(sparse: true, free: 0) }
    let file = keep.folder.appendingPathComponent("Debian.notvm")
    #expect(await keep.library.export(machine, to: file) == false)
    #expect(!FileManager.default.fileExists(atPath: file.path))
    #expect(keep.library.problem?.contains("Not enough room") == true)
}

@Test func aSystemStillToBeInstalledIsToldTheRoomItNeeds() {
    var facts = Health.Facts(macFree: 9 << 30, installNeed: Health.installNeed(.windows))
    #expect(Health.problems(facts) == [.installRoom])
    facts.installNeed = Health.installNeed(.linux)
    #expect(Health.problems(facts) == [.macDiskLow])
    facts.macFree = 100 << 30
    #expect(Health.problems(facts).isEmpty)
}

@Test func aSmallSystemIsNotToldItNeedsADesktopsRoom() {
    #expect(Health.installNeed(.linux, installer: "/x/alpine-standard-3.23.0-aarch64.iso") == nil)
    #expect(Health.installNeed(.linux, installer: "/x/debian.iso") == Health.installNeed(.linux))
}
