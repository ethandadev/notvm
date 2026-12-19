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

@MainActor @Test func aMachineThatStoppedFilmsNoMore() {
    let (kept, gone) = (UUID(), UUID())
    let recordings = Recordings()
    recordings.begin(kept, file: URL(fileURLWithPath: "/tmp/a.mp4"))
    recordings.begin(gone, file: URL(fileURLWithPath: "/tmp/b.mp4"))
    recordings.end(except: [kept])
    #expect(recordings.active.keys.sorted { $0.uuidString < $1.uuidString } == [kept])
}
