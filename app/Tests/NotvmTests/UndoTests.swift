import Foundation
import Testing

@testable import Notvm

@MainActor private func library(in folder: URL) -> Library {
    setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
    return Library()
}

private func disk(_ name: String, in folder: URL) throws -> URL {
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let file = folder.appendingPathComponent(name)
    try Data().write(to: file)
    return file
}

@MainActor @Test func aRemovedMachineComesBackWhereItWasWithItsSettings() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let ids = try ["a.img", "b.img", "c.img"].map { try #require(library.add(disk: disk($0, in: folder))) }
    var middle = try #require(library.machines.first { $0.id == ids[1] })
    (middle.name, middle.cpus, middle.memoryGB) = ("Work", 3, 5)
    library.update(middle)

    let removed = try #require(library.removeKeepingDisk(ids[1]))
    #expect(library.machines.map(\.name) == ["a", "c"])
    #expect(removed.index == 1 && removed.canBeRestored)

    let back = try #require(library.restore(removed))
    #expect(library.machines.map(\.name) == ["a", "Work", "c"])
    // The same number, so the ssh host key's name is the same.
    #expect(back == ids[1])
    let restored = try #require(library.machines.first { $0.id == back })
    #expect(restored.cpus == 3 && restored.memoryGB == 5 && restored.disk == middle.disk)
}

@MainActor @Test func aMachineThatCannotBeTakenOffOrWhoseDiskIsGoneIsNotBroughtBack() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let file = try disk("a.img", in: folder)
    let id = try #require(library.add(disk: file))
    #expect(library.removeKeepingDisk(UUID()) == nil)
    let removed = try #require(library.removeKeepingDisk(id))
    try FileManager.default.removeItem(at: file)
    #expect(!removed.canBeRestored)
    #expect(library.restore(removed) == nil)
    #expect(library.machines.isEmpty)
    // And no offer is made for it.
    #expect(Notices.shared.offerUndo(of: removed, in: library) == nil)
}

@MainActor @Test func theOfferToUndoLastsAWhileThenGoesAndItsButtonPutsTheMachineBack() async throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let id = try #require(library.add(disk: disk("a.img", in: folder)))
    let notices = Notices()

    let removed = try #require(library.removeKeepingDisk(id))
    let first = try #require(notices.offerUndo(of: removed, in: library, lasting: .milliseconds(80)))
    #expect(notices.items.map(\.id) == [first])
    #expect(notices.items[0].action?.title == String(localized: "Undo"))
    // Waited for, not slept through: a busy test run can hold the timer up.
    for _ in 0..<100 where !notices.items.isEmpty { try await Task.sleep(for: .milliseconds(50)) }
    #expect(notices.items.isEmpty)
    #expect(library.machines.isEmpty)

    let second = try #require(notices.offerUndo(of: removed, in: library, lasting: .seconds(30)))
    let notice = try #require(notices.items.first { $0.id == second })
    notices.perform(notice)
    #expect(notices.items.isEmpty)
    #expect(library.machines.count == 1)
    #expect(library.page == .machine(library.machines[0].id))
}

@MainActor @Test func noticesAreFewAndEachCanBeDismissed() {
    let notices = Notices()
    let ids = (1...5).map { notices.post("Note \($0)", lasting: .seconds(30)) }
    #expect(notices.items.count == 3)
    #expect(notices.items.map(\.id) == Array(ids.suffix(3)))
    notices.dismiss(ids[4])
    #expect(notices.items.count == 2)
}

@MainActor @Test func aMachineIsNotListedTwiceWhenPutBack() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let id = try #require(library.add(disk: disk("a.img", in: folder)))
    let removed = try #require(library.removeKeepingDisk(id))
    #expect(library.restore(removed) == id)
    #expect(library.restore(removed) == nil)
    #expect(library.machines.count == 1)
}

@MainActor @Test func theEditMenuPutsBackTheLastRemovedMachineOnceItsNoticeHasGone() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let ids = try ["a.img", "b.img", "c.img"].map { try #require(library.add(disk: disk($0, in: folder))) }
    #expect(!library.canPutBack)

    let removed = try #require(library.removeKeepingDisk(ids[1]))
    #expect(library.lastRemoved == removed && library.canPutBack)
    library.putBackLastRemoved()
    #expect(library.machines.map(\.id) == ids)
    #expect(library.page == .machine(ids[1]))
    #expect(library.lastRemoved == nil && !library.canPutBack)
}

@MainActor @Test func anOlderUndoLeavesTheLastRemovalForTheMenu() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let ids = try ["a.img", "b.img"].map { try #require(library.add(disk: disk($0, in: folder))) }
    let first = try #require(library.removeKeepingDisk(ids[0]))
    let second = try #require(library.removeKeepingDisk(ids[1]))
    #expect(library.restore(first) == ids[0])
    #expect(library.lastRemoved == second && library.canPutBack)
}

@MainActor @Test func withVoiceOverANoticeWithSomethingToDoStaysHalfAMinute() throws {
    let notices = Notices()
    notices.voiceOverOn = { true }
    let action = Notice.Action(title: "Show") {}
    #expect(notices.wait(of: notices.post("a", action: action)) == .seconds(30))
    #expect(notices.wait(of: notices.post("b", action: action, lasting: .seconds(12))) == .seconds(30))
    #expect(notices.wait(of: notices.post("c", action: action, lasting: .seconds(60))) == .seconds(60))
    #expect(notices.wait(of: notices.post("d")) == Notices.plain)
    notices.voiceOverOn = { false }
    #expect(notices.wait(of: notices.post("e", action: action)) == Notices.withAction)
    #expect(notices.wait(of: notices.post("f", action: action, lasting: .seconds(12))) == .seconds(12))
}

@MainActor @Test func aNoticeIsSpokenWithWhatItOffers() {
    var notice = Notice(text: "Removed", symbol: "minus.circle", actions: [.init(title: "Undo") {}])
    notice.spokenAfter = "Also in the Edit menu"
    #expect(notice.spoken == "Removed. Undo. Also in the Edit menu")
    #expect(Notice(text: "Done", symbol: "checkmark").spoken == "Done")
}
