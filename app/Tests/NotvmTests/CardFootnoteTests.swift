import Foundation
import Testing

@testable import Notvm

@Test func theCardSaysWhatTheDiskTakesOfItsSize() throws {
    var space = try #require(DiskSpace("/dev/null"))
    space.size = 64 << 30
    space.used = 12 << 30
    #expect(space.ofSize == "12 GB of 64 GB")
    space.used = 64 << 30
    #expect(space.ofSize == "64 GB of 64 GB")
}
