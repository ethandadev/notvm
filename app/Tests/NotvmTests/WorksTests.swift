import Foundation
import Testing

@testable import Notvm

/// What says it works, works.

@Test func typingIntoAMachineThatHasDiedIsAnErrorAndNoSignal() throws {
    let input = Library.machineInput()
    #expect(fcntl(input.fileHandleForWriting.fileDescriptor, F_GETNOSIGPIPE) == 1)
    try input.fileHandleForReading.close()
    // Without the flag this write raises SIGPIPE, which ends the whole test run. While macOS starts a program, as other
    // tests do, that program has a copy of the end closed above for a millisecond or so, and a write still succeeds.
    #expect(throws: (any Error).self) {
        for _ in 0..<1000 {
            try input.fileHandleForWriting.write(contentsOf: Data("root\r".utf8))
            usleep(5000)
        }
    }
}

/// A library of its own in a temporary folder, with one machine whose disk is there, that asks no machine how it is
/// and runs a program that always fails in the place of notvm.
@MainActor private func library(in folder: URL) throws -> (Library, Machine) {
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.binaryOverride = URL(fileURLWithPath: "/usr/bin/false")
    let disk = folder.appendingPathComponent("a.img")
    try Data(repeating: 0, count: 512).write(to: disk)
    let id = try #require(library.add(disk: disk))
    return (library, try #require(library.machines.first { $0.id == id }))
}

private func temporaryFolder() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
}

@MainActor @Test func aShortcutThatCannotStartOrSnapshotFailsAndSaysWhy() async throws {
    let folder = temporaryFolder()
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, machine) = try library(in: folder)

    await #expect(throws: NotvmIntentError.self) { try await IntentLibrary.snapshot(of: machine, in: library) }
    try FileManager.default.removeItem(atPath: machine.disk)
    let error = #expect(throws: NotvmIntentError.self) { try IntentLibrary.start(machine, in: library) }
    guard case .failed(let why) = try #require(error) else {
        Issue.record("Not the app's words: \(String(describing: error))")
        return
    }
    #expect(why.contains("disk file is missing"))
    // The same words a second time are still this call's, and not taken for a disk that is busy.
    let again = #expect(throws: NotvmIntentError.self) { try IntentLibrary.start(machine, in: library) }
    guard case .failed = try #require(again) else {
        Issue.record("Not the app's words the second time: \(String(describing: again))")
        return
    }
}

@MainActor @Test func aSuspendedMachineIsNotAnnouncedAsStopped() throws {
    let folder = temporaryFolder()
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, machine) = try library(in: folder)
    var said: [String] = []
    library.notify = { said.append($1); _ = ($0, $2) }
    library.appIsInFront = { false }
    let status = try #require(Control.Status("running 12345 \(machine.disk)"))
    // Gone only after two answers are missed.
    func runAndLeave() {
        library.apply([machine.id: status])
        library.apply([:])
        library.apply([:])
        library.apply([:])
    }

    try Data("saved".utf8).write(to: URL(fileURLWithPath: Library.savedState(of: machine.disk)))
    runAndLeave()
    #expect(!library.running.contains(machine.id))
    #expect(said.isEmpty)

    try FileManager.default.removeItem(atPath: Library.savedState(of: machine.disk))
    runAndLeave()
    #expect(said == ["The machine has stopped."])
}

@Test func aTagFindsTheSameMachinesInTheSidebarTheOverviewAndThePalette() {
    var tagged = Machine(name: "Build box", system: .linux, disk: "a.img")
    tagged.tags = ["Work", "arm"]
    let plain = Machine(name: "Games", system: .windows, disk: "b.img")
    let machines = [tagged, plain]
    let titles = machines.map { "Start \($0.name)" }

    let sidebar = LibraryFilter.filter(machines, query: "work") { _ in .off }
    let overview = OverviewOrder.filter(machines, query: "work") { _ in .off }
    let palette = PaletteSearch.matches("work", in: titles, tags: machines.map { $0.tags ?? [] }).map { machines[$0] }
    #expect(sidebar.map(\.name) == ["Build box"])
    #expect(overview == sidebar)
    #expect(palette == sidebar)
    // A verb and a tag together, and nothing for a machine without it.
    #expect(PaletteSearch.matches("start wor", in: titles, tags: machines.map { $0.tags ?? [] }) == [0])
    #expect(PaletteSearch.matches("work", in: titles).isEmpty)
}

@MainActor @Test func theAppGivesNoTwoMachinesTheSameName() async throws {
    let folder = temporaryFolder()
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, _) = try library(in: folder)
    func disk(_ path: String) throws -> URL {
        let file = folder.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(repeating: 0, count: 512).write(to: file)
        return file
    }
    func name(_ id: UUID?) -> String? { library.machines.first { $0.id == id }?.name }

    // The person's own file name is kept, and numbered when it is taken.
    #expect(name(library.add(disk: try disk("other/a.img"))) == "a 2")

    // A Mac's disk is copied as a file, without the tool that the other systems' take.
    var original = try #require(library.machines.first)
    (original.name, original.system) = ("X", .macos)
    library.update(original)
    let first = await library.duplicate(original)
    let second = await library.duplicate(original)
    #expect(name(first) == "X copy")
    #expect(name(second) == "X copy 2")
    original.template = true
    library.update(original)
    #expect(name(await library.duplicate(original)) == "X 2")
}

@Test func anInstallerAndAnImageAreCalledAfterTheirSystem() {
    #expect(MachineNaming.base(forImage: "debian-13.2.0-arm64-netinst.iso") == "Debian")
    #expect(MachineNaming.base(forImage: "ubuntu-24.04.3-live-server-arm64.iso") == "Ubuntu Server 24.04 LTS")
    #expect(MachineNaming.base(forImage: "Win11_24H2_English_Arm64.iso") == "Windows 11")
    #expect(MachineNaming.base(forImage: "Windows_Server_2025_Arm64.iso") == "Windows_Server_2025_Arm64")
    #expect(MachineNaming.base(forImage: "win10-arm.iso") == "win10-arm")
    #expect(MachineNaming.base(forImage: "my disk.img") == "my disk")
}

@MainActor @Test func renamingToATakenNameIsAllowedAndSaidSo() throws {
    let folder = temporaryFolder()
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, first) = try library(in: folder)
    let file = folder.appendingPathComponent("b.img")
    try Data(repeating: 0, count: 512).write(to: file)
    let second = try #require(library.add(disk: file))
    #expect(library.rename(second, to: first.name.uppercased()))
    #expect(Notices.shared.items.contains { $0.text == "Another machine is also called “A”." })
}

@MainActor @Test func twoImagesImportedAtOnceAreNotCalledTheSame() async throws {
    let folder = temporaryFolder()
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, _) = try library(in: folder)
    // In the place of `notvm img import <image> <disk>`, slow enough that both are being copied at once.
    let tool = folder.appendingPathComponent("import")
    try Data("#!/bin/sh\n[ \"$2\" = needs ] && exit 0\nsleep 0.3\ncp \"$3\" \"$4\"\n".utf8).write(to: tool)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    library.binaryOverride = tool
    let images = ["Win11_a.vhdx", "Win11_b.vhdx"].map { folder.appendingPathComponent($0) }
    for image in images { try Data("image".utf8).write(to: image) }

    async let first = library.importDisk(images[0])
    async let second = library.importDisk(images[1])
    let ids = [await first, await second]
    let names = ids.compactMap { id in library.machines.first { $0.id == id }?.name }
    #expect(names.sorted() == ["Windows 11", "Windows 11 2"])
}
