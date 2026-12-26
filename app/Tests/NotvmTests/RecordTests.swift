import Foundation
import Testing

@testable import Notvm

@Suite struct RecordAndSendTests {
    @Test func aFilmIsAskedForByItsWholePathWithOrWithoutSound() {
        #expect(Library.recordRequest(to: "/tmp/a b.mp4", sound: false) == "record 0 /tmp/a b.mp4")
        #expect(Library.recordRequest(to: "/tmp/a.mp4", sound: true) == "record sound 0 /tmp/a.mp4")
        #expect(Library.recordRequest(to: "relative.mp4", sound: false) == nil)
        #expect(Library.recordRequest(to: "/tmp/a\nsend /etc/passwd", sound: false) == nil)
        #expect(Library.recordRequest(to: "/tmp/a\r\nb.mp4", sound: false) == nil)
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

@MainActor @Test func theFilmOfAKilledMachineIsGivenItsName() throws {
    let keep = try Keep("film-killed")
    let store = try #require(UserDefaults(suiteName: "notvm-takes-\(UUID().uuidString)"))
    let dead = Process()
    dead.executableURL = URL(fileURLWithPath: "/usr/bin/true")
    try dead.run()
    dead.waitUntilExit()
    let file = try keep.file("a.img").deletingLastPathComponent().appending(path: "cut.mp4")
    let part = "\(file.path).\(dead.processIdentifier).part.mp4"
    try Data("film".utf8).write(to: URL(fileURLWithPath: part))
    let recordings = Recordings(store: store)
    // One whose process lives is still being written, and is left alone.
    let alive = "\(file.path).\(getpid()).part.mp4"
    try Data("being made".utf8).write(to: URL(fileURLWithPath: alive))
    recordings.begin(UUID(), file: file, pid: getpid())
    recordings.end(except: [])
    #expect(!FileManager.default.fileExists(atPath: file.path))
    recordings.begin(UUID(), file: file, pid: dead.processIdentifier)
    recordings.end(except: [])
    #expect(try String(contentsOf: file, encoding: .utf8) == "film")
    #expect(!FileManager.default.fileExists(atPath: part))
    #expect(FileManager.default.fileExists(atPath: alive))
}

private func status(_ pid: Int) throws -> Control.Status {
    try #require(Control.Status("running \(pid) /tmp/disk.img"))
}

@MainActor @Test func aFilmIsFoundAgainForTheProcessThatBeganIt() throws {
    let suite = "notvm-takes-\(UUID().uuidString)"
    let store = try #require(UserDefaults(suiteName: suite))
    defer { store.removePersistentDomain(forName: suite) }
    let (still, restarted, stopped) = (UUID(), UUID(), UUID())
    let before = Recordings(store: store)
    for (id, pid) in [(still, 100), (restarted, 200), (stopped, 300)] {
        before.begin(id, file: URL(fileURLWithPath: "/tmp/\(pid).mp4"), pid: Int32(pid))
    }
    let after = Recordings(store: store)
    #expect(after.active.isEmpty)
    after.match([still: try status(100), restarted: try status(201)])
    #expect(after.active.keys.map { $0 } == [still])
    #expect(after.active[still]?.file.path == "/tmp/100.mp4")
    // What was dropped is not kept for the launch after, and a process that takes the place of the filming one films not.
    let third = Recordings(store: store)
    third.match([still: try status(100), restarted: try status(200), stopped: try status(300)])
    #expect(third.active.keys.map { $0 } == [still])
    third.match([still: try status(101)])
    #expect(third.active.isEmpty)
    #expect(store.data(forKey: "recordings") == nil)
}

@MainActor @Test func aFilmThatHadEndedIsSaidSoAndOneThatCannotBeAskedIsKept() async throws {
    let suite = "notvm-takes-\(UUID().uuidString)"
    let store = try #require(UserDefaults(suiteName: suite))
    defer { store.removePersistentDomain(forName: suite) }
    let keep = try Keep("film")
    let machine = Machine(name: "Film", system: .linux, disk: try keep.file("a.img").path)
    try keep.add(machine)
    let recordings = Recordings(store: store)
    recordings.begin(machine.id, file: URL(fileURLWithPath: "/tmp/a.mp4"), pid: 100)
    var asked: [String] = []
    await keep.library.endRecording(of: machine.id, in: recordings) { _, request, _ in
        asked.append(request)
        return nil
    }
    #expect(recordings.active[machine.id] != nil)
    await keep.library.endRecording(of: machine.id, in: recordings) { _, _, _ in "nothing is being recorded" }
    #expect(recordings.active.isEmpty)
    #expect(asked == ["record stop"])
    #expect(Notices.shared.items.contains { $0.text == "The recording had already ended." })
}

@MainActor @Test func aFilmThatCouldNotBeFinishedSaysWhyAndASecondStopWaitsForTheFirst() async throws {
    let suite = "notvm-takes-\(UUID().uuidString)"
    let store = try #require(UserDefaults(suiteName: suite))
    defer { store.removePersistentDomain(forName: suite) }
    let keep = try Keep("film-failed")
    let machine = Machine(name: "Film", system: .linux, disk: try keep.file("a.img").path)
    try keep.add(machine)
    let recordings = Recordings(store: store)
    recordings.begin(machine.id, file: URL(fileURLWithPath: "/tmp/a.mp4"), pid: 100)
    var asked = 0
    await keep.library.endRecording(of: machine.id, in: recordings) { _, _, _ in
        asked += 1
        // Pressed again while the first is still waiting.
        await keep.library.endRecording(of: machine.id, in: recordings) { _, _, _ in
            asked += 1
            return "nothing is being recorded"
        }
        #expect(recordings.active[machine.id] != nil)
        return "the disk is full"
    }
    #expect(asked == 1)
    #expect(recordings.active.isEmpty)
    #expect(keep.library.problem == "The disk is full.")
}
