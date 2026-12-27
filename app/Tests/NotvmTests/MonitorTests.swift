import AppKit
import Testing

@testable import Notvm

private func monitors(_ machine: Machine) -> String? {
    let args = machine.arguments(firmware: "/fw", capture: "/cap")
    return args.firstIndex(of: "--monitors").map { args[$0 + 1] }
}

@Test func monitorsAreAskedForOnlyWithTheGraphicsCardAndOnlyMoreThanOne() {
    var machine = Machine(name: "a", system: .linux, disk: "/a.img")
    #expect(monitors(machine) == nil && machine.monitorCount == 1)
    machine.monitors = 1
    #expect(monitors(machine) == nil)
    machine.monitors = 3
    #expect(monitors(machine) == "3" && machine.monitorCount == 3)
    machine.system = .custom
    #expect(monitors(machine) == "3")
    // More than `notvm` takes would stop the machine from starting.
    machine.monitors = 9
    #expect(monitors(machine) == "4")
    machine.graphics = false
    #expect(monitors(machine) == nil && machine.monitorCount == 1)
    machine.graphics = true
    machine.system = .windows
    #expect(monitors(machine) == nil && machine.monitorCount == 1)
}

@Test func anImportedMachineKeepsItsMonitorsWithinWhatThereAre() {
    var machine = Machine(name: "a", system: .linux, disk: "/a.img")
    #expect(machine.imported().monitors == nil)
    machine.monitors = 400
    #expect(machine.imported().monitors == Machine.mostMonitors)
}

@MainActor @Test func aPictureIsTakenOfEveryMonitorAndTheOthersFilesAreNotLeft() async throws {
    let keep = try Keep("each-monitor")
    var two = Machine(name: "a", system: .linux, disk: try keep.file("a.img").path)
    two.monitors = 3
    let machine = try keep.add(two)
    var asked: [String] = []
    // The machine was started with two, so the third is refused.
    keep.library.control = { _, line, _ in
        asked.append(line)
        guard !line.contains("monitor=2"), let path = line.split(separator: " ").last else { return "error" }
        try? Data(line.utf8).write(to: URL(fileURLWithPath: String(path)))
        return "ok"
    }
    let file = keep.folder.appendingPathComponent("look.png")
    let taken = try #require(await keep.library.screens(of: machine, width: 480, into: file, within: 100))
    #expect(taken.count == 2)
    #expect(asked.map { $0.split(separator: " ").dropLast().joined(separator: " ") }
        == ["screenshot 480", "screenshot monitor=1 480", "screenshot monitor=2 480"])
    #expect(!FileManager.default.fileExists(atPath: keep.folder.appendingPathComponent("look.1.png").path))
}
