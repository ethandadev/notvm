import Foundation
import Testing

@testable import Notvm

private let machines = [
    Machine(name: "Windows 11", system: .windows, disk: "w.img"),
    Machine(name: "Arch Linux", system: .linux, disk: "a.img"),
    Machine(name: "Café Debian", system: .linux, disk: "d.img"),
    Machine(name: "macOS Tahoe", system: .macos, disk: "m.img"),
]

private func names(_ query: String, running: Set<String> = []) -> [String] {
    LibraryFilter.filter(machines, query: query) { machine in
        MachineState(running: running.contains(machine.name), paused: false, suspended: false, template: false)
    }.map(\.name)
}

@Test func aBlankQueryLeavesEveryMachine() {
    #expect(names("").count == 4)
    #expect(names("   \t").count == 4)
}

@Test func theQueryFindsByNameSystemAndState() {
    #expect(names("arch") == ["Arch Linux"])
    #expect(names("LINUX") == ["Arch Linux", "Café Debian"])
    #expect(names("macos") == ["macOS Tahoe"])
    #expect(names("running", running: ["Arch Linux"]) == ["Arch Linux"])
    #expect(names("off", running: ["Arch Linux"]).count == 3)
}

@Test func everyWordHasToMatchAndAccentsAndCaseDoNotMatter() {
    #expect(names("linux off", running: ["Arch Linux"]) == ["Café Debian"])
    #expect(names("cafe") == ["Café Debian"])
    #expect(names("  win   11 ") == ["Windows 11"])
    #expect(names("windows linux").isEmpty)
    #expect(names("zzz").isEmpty)
}

@Test func theStateIsToldFromHowTheMachineIs() {
    #expect(MachineState(running: true, paused: true, suspended: false, template: false) == .paused)
    #expect(MachineState(running: true, paused: false, suspended: true, template: true) == .running)
    #expect(MachineState(running: false, paused: false, suspended: true, template: false) == .suspended)
    #expect(MachineState(running: false, paused: false, suspended: false, template: true) == .template)
    #expect(MachineState(running: false, paused: false, suspended: false, template: false) == .off)
    #expect(MachineState.allCases.allSatisfy { !$0.title.isEmpty })
}

@MainActor @Test func aMachineIsRenamedByItsNumberAndNeverToNothing() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
    let library = Library()
    let disk = folder.appendingPathComponent("one.img")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    try Data().write(to: disk)
    let id = try #require(library.add(disk: disk))
    #expect(library.rename(id, to: "  Work  "))
    #expect(library.machines.first?.name == "Work")
    #expect(!library.rename(id, to: "Work"))
    #expect(!library.rename(id, to: "   "))
    #expect(library.machines.first?.name == "Work")
    #expect(!library.rename(UUID(), to: "Other"))
}

/// Without a process number a posed machine gives no answer, and is drawn as running.
@MainActor
@Test func theSnapshotsPauseTheMachineTheySayIsPaused() throws {
    let keep = try Keep("posed-paused")
    keep.library.stillLife = true
    let id = UUID()
    keep.library.pose(id, Samples.running(.windows, paused: true))
    #expect(keep.library.statuses[id]?.paused == true)
}
