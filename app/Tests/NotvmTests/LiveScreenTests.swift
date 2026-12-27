import Foundation
import Testing

@testable import Notvm

/// The app's part in Live Screen: asking the machine's window for it.
@MainActor
private func machine(_ name: String, _ system: Machine.System = .linux) throws -> (Keep, Machine) {
    let keep = try Keep(name)
    keep.library.stillLife = true
    let machine = try keep.add(Machine(name: "Debian", system: system, disk: try keep.file("a.img").path))
    // No process to bring to the front.
    keep.library.pose(machine.id, .init(running: true, pid: 0))
    return (keep, machine)
}

@MainActor @Test func theWindowIsAskedOnceToFreeze() async throws {
    let (keep, machine) = try machine("live")
    var asked: [String] = []
    keep.library.control = { _, request, _ in
        asked.append(request)
        return "ok"
    }
    let command = PaletteCommand.all(in: keep.library, hooks: .init()).first { $0.id == "live \(machine.id)" }
    #expect(command?.title == "Freeze Live Screen of Debian")
    await keep.library.freezeScreen(of: machine.id).value
    #expect(asked == ["live-screen on"])
    #expect(keep.library.problem == nil)
}

@MainActor @Test func aMachineOfAnOlderNotvmSaysWhatHelps() async throws {
    let (keep, machine) = try machine("live-older")
    keep.library.control = { _, _, _ in "unknown request" }
    await keep.library.freezeScreen(of: machine.id).value
    #expect(keep.library.problem?.contains("start it again") == true)
}

@MainActor @Test func aMacHasNoLiveScreen() throws {
    let (keep, machine) = try machine("live-mac", .macos)
    #expect(!PaletteCommand.all(in: keep.library, hooks: .init()).contains { $0.id == "live \(machine.id)" })
}
