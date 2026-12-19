import Foundation
import Testing

@testable import Notvm

@Suite struct SendTests {
    @Test func onlyFilesWithSafeNamesAreSent() {
        let files = [URL(fileURLWithPath: "/tmp/a.txt"), URL(string: "https://example.com/x")!,
                     URL(fileURLWithPath: "/tmp/bad\nname")]
        #expect(Library.sendable(files) == ["/tmp/a.txt"])
    }
}
