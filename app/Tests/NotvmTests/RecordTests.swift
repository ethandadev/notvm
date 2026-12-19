import Foundation
import Testing

@testable import Notvm

@Suite struct RecordAndSendTests {
    @Test func aFilmIsAskedForByItsWholePathWithOrWithoutSound() {
        #expect(Library.recordRequest(to: "/tmp/a b.mp4", sound: false) == "record 0 /tmp/a b.mp4")
        #expect(Library.recordRequest(to: "/tmp/a.mp4", sound: true) == "record sound 0 /tmp/a.mp4")
        #expect(Library.recordRequest(to: "relative.mp4", sound: false) == nil)
        #expect(Library.recordRequest(to: "/tmp/a\nsend /etc/passwd", sound: false) == nil)
    }
}
