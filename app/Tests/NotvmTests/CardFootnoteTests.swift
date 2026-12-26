import Foundation
import Testing

@testable import Notvm

@Test func theCardSaysWhatTheDiskTakesOfItsSize() throws {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).img")
    #expect(FileManager.default.createFile(atPath: file.path, contents: nil))
    defer { try? FileManager.default.removeItem(at: file) }
    let handle = try FileHandle(forWritingTo: file)
    try handle.truncate(atOffset: 64 << 30)
    try handle.close()
    let space = try #require(DiskSpace(file.path))
    #expect(space.ofSize == "\(DiskSpace.format(space.used)) of \(DiskSpace.capacity(64 << 30))")
}
