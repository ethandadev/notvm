import Foundation
import Testing

@testable import Notvm

/// Keep on Top: the tick says what the machine's window does, through a reset, a stop and the app opened again.
@MainActor
private final class Window {
    let keep: Keep
    let machine: Machine
    var asked: [String] = []
    var answer = "ok"

    init(_ name: String, _ system: Machine.System = .linux) throws {
        keep = try Keep(name)
        keep.library.stillLife = true
        machine = try keep.add(Machine(name: "Debian", system: system, disk: try keep.file("a.img").path))
        keep.library.pose(machine.id, .init(running: true, pid: 4242))
        keep.library.control = { [unowned self] _, request, _ in
            asked.append(request)
            return answer
        }
    }

    var ticked: Bool { keep.library.onTop.contains(machine.id) }
    var command: PaletteCommand? {
        PaletteCommand.all(in: keep.library, hooks: .init()).first { $0.id == "top \(machine.id)" }
    }

    func toggle() async { await keep.library.toggleOnTop(machine.id).value }

    /// Wait for what `noteWindow` asks on the side.
    func wait(until done: () -> Bool) async throws {
        while !done() { try await Task.sleep(for: .milliseconds(5)) }
    }
}

@MainActor @Test func theWindowIsKeptOnTopAndLetGo() async throws {
    let window = try Window("top")
    #expect(window.command?.title == "Keep Debian on Top")
    await window.toggle()
    #expect(window.ticked)
    #expect(window.command?.title == "Stop Keeping Debian on Top")
    await window.toggle()
    #expect(!window.ticked)
    #expect(window.asked == ["on-top on", "on-top off"])
}

@MainActor @Test func anOlderNotvmGetsNoTick() async throws {
    let window = try Window("older")
    window.answer = "unknown request"
    await window.toggle()
    #expect(!window.ticked)
    #expect(window.keep.library.problem != nil)
}

@MainActor @Test func aMacCannotBeKeptOnTop() throws {
    let window = try Window("apple", .macos)
    #expect(window.command == nil)
}

@MainActor @Test func aNewProcessIsAskedAgain() async throws {
    let window = try Window("reset")
    await window.toggle()
    window.keep.library.noteWindow(of: window.machine.id, pid: 5151)
    try await window.wait { window.asked.count == 2 }
    #expect(window.asked == ["on-top on", "on-top on"])
    #expect(window.ticked)
    // The new process is the one kept now.
    window.keep.library.onTop = []
    window.keep.library.noteWindow(of: window.machine.id, pid: 5151)
    #expect(window.ticked && window.asked.count == 2)
}

@MainActor @Test func aNewProcessThatCannotLosesTheTickWithoutAWord() async throws {
    let window = try Window("cannot")
    await window.toggle()
    window.answer = "unknown request"
    window.keep.library.noteWindow(of: window.machine.id, pid: 5151)
    try await window.wait { !window.ticked }
    #expect(window.keep.library.problem == nil)
}

@MainActor @Test func aStopForgets() async throws {
    let window = try Window("stopped")
    await window.toggle()
    window.keep.library.forgetWindow(of: window.machine.id)
    #expect(!window.ticked)
    window.keep.library.noteWindow(of: window.machine.id, pid: 4242)
    #expect(!window.ticked)
}

@MainActor @Test func theAppOpenedAgainShowsTheTick() async throws {
    let window = try Window("again")
    await window.toggle()
    // Another library, as the next run of the app makes one; the settings are what it has of the last.
    let next = try Keep("after")
    next.library.noteWindow(of: window.machine.id, pid: 4242)
    #expect(next.library.onTop.contains(window.machine.id))
    // In another process the machine was started afresh, and its window is an ordinary one.
    next.library.onTop = []
    next.library.noteWindow(of: window.machine.id, pid: 5151)
    #expect(!next.library.onTop.contains(window.machine.id))
    next.library.noteWindow(of: window.machine.id, pid: 4242)
    #expect(!next.library.onTop.contains(window.machine.id))
}
