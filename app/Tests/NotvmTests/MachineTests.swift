import Foundation
import Testing

@testable import Notvm

private func arguments(_ machine: Machine) -> [String] {
    machine.arguments(firmware: "efi.fd", capture: "net.pcap")
}

@Test func windowsBootsSecurelyWithTheUSBAdapter() {
    let args = arguments(Machine(name: "w", system: .windows, disk: "w.img"))
    #expect(args.contains("--secure-boot"))
    #expect(args.firstIndex(of: "--nic").map { args[$0 + 1] } == "usb")
    #expect(!args.contains("--gpu"))
    #expect(!args.contains("--no-audio"))
}

@Test func windowsIsNotOfferedASharedFolder() {
    var machine = Machine(name: "w", system: .windows, disk: "w.img")
    machine.share = "/tmp/folder"
    #expect(!arguments(machine).contains("--share-ro"))
    machine.system = .linux
    #expect(arguments(machine).contains("--share-ro"))
    machine.shareWritable = true
    #expect(arguments(machine).contains("--share"))
}

@Test func onlyLinuxAndCustomMachinesReturnMemory() {
    var machine = Machine(name: "m", system: .linux, disk: "m.img")
    #expect(!arguments(machine).contains("--balloon"))
    machine.returnMemory = true
    #expect(arguments(machine).contains("--balloon"))
    machine.system = .windows
    #expect(!arguments(machine).contains("--balloon"))
}

@Test func aCustomMachineWithoutUSBHasNoUSBNetwork() {
    var machine = Machine(name: "c", system: .custom, disk: "c.img")
    machine.hardware = Machine.Hardware(network: .usb, secureBoot: false, tpm: false, usb: false)
    let args = arguments(machine)
    #expect(args.contains("--no-net"))
    #expect(args.contains("--no-tpm"))
    #expect(args.contains("--no-usb"))
    #expect(!args.contains("--nic"))
}

@Test func developerOptionsComeLast() {
    var machine = Machine(name: "l", system: .linux, disk: "l.img")
    machine.advanced.forward = "2222:22, 8080:80"
    machine.advanced.capture = true
    machine.advanced.options = "--mem 4096"
    let args = arguments(machine)
    #expect(args.suffix(8) == ["--forward", "2222:22", "--forward", "8080:80", "--pcap", "net.pcap", "--mem", "4096"])
}

@Test func aListFromAnEarlierVersionStillReads() throws {
    let saved = """
        [{"id":"11111111-1111-1111-1111-111111111111","name":"old","system":"Linux","disk":"/d.img","cpus":2,
          "memoryGB":2,"width":1280,"height":800,"sound":true,"graphics":false,"acceleration":false}]
        """
    let machines = try JSONDecoder().decode([Machine].self, from: Data(saved.utf8))
    #expect(machines.first?.name == "old")
    #expect(machines.first?.hardware.tpm == true)
}

@Test func socketsAreNamedAsNotvmNamesThem() {
    // The same value as notvm's own test.
    #expect(Control.socketName("/tmp/a.img") == "48c497b38b6d3742.sock")
    #expect(Control.ask("/nowhere/at/all", "status") == nil)
}

@Test func theWindowIsNamedAndThePointerFollowsUnlessAskedNot() {
    var machine = Machine(name: "My box", system: .linux, disk: "b.img")
    var args = arguments(machine)
    #expect(args.firstIndex(of: "--title").map { args[$0 + 1] } == "My box")
    #expect(!args.contains("--pointer"))
    #expect(!args.contains("--fullscreen"))
    machine.captureMouse = true
    machine.fullScreen = true
    args = arguments(machine)
    #expect(args.firstIndex(of: "--pointer").map { args[$0 + 1] } == "mouse")
    #expect(args.contains("--fullscreen"))
}

@Test func statusAnswersAreRead() {
    #expect(Control.Status("running 42 /tmp/a disk.img")?.pid == 42)
    #expect(Control.Status("paused 7 /d.img")?.paused == true)
    #expect(Control.Status("unknown request") == nil)
    #expect(Control.Status("") == nil)
}

@Test func theMeterReadsThisProcess() throws {
    var meter = Meter()
    let read = meter.read(getpid())
    let first = try #require(read)
    #expect(first.memory > 1 << 20)
    #expect(meter.read(-1) == nil)
}

@Test @MainActor func aDiskGrowsButNeverShrinks() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("grow-\(getpid())")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let disk = dir.appendingPathComponent("d.img")
    try Data(count: 10).write(to: disk)
    // A library of its own, so that nothing of the user's is read or started.
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    let machine = Machine(name: "g", system: .linux, disk: disk.path)
    library.grow(machine, toGigabytes: 2)
    #expect(DiskSpace(disk.path)?.size == 2 << 30)
    library.grow(machine, toGigabytes: 1)
    #expect(DiskSpace(disk.path)?.size == 2 << 30)
    #expect(library.problem != nil)
}

@Test @MainActor func droppedFilesBecomeMachinesAndRemovingTrashesWhatTheAppMade() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("drop-\(getpid())")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    let iso = dir.appendingPathComponent("Windows11.iso")
    let img = dir.appendingPathComponent("old.img")
    let note = dir.appendingPathComponent("notes.txt")
    for file in [iso, img, note] { try Data(count: 4).write(to: file) }
    #expect(library.accept([note]) == false)
    #expect(library.accept([dir]) == false)
    #expect(library.accept([iso]))
    #expect(library.machines.last?.system == .windows)
    #expect(library.machines.last?.installer == iso.path)
    let made = try #require(library.machines.last)
    #expect(library.owns(made))
    #expect(library.accept([img]))
    let pointed = try #require(library.machines.last)
    #expect(!library.owns(pointed))
    // Removing a disk that was only pointed at leaves the file alone, even when asked to trash it.
    library.remove(pointed.id, trash: true)
    #expect(FileManager.default.fileExists(atPath: img.path))
    // One the app made goes to the Trash with what sits beside it.
    try Data(count: 1).write(to: URL(fileURLWithPath: made.disk + ".nvram"))
    library.remove(made.id, trash: true)
    #expect(!FileManager.default.fileExists(atPath: made.disk))
    #expect(!FileManager.default.fileExists(atPath: made.disk + ".nvram"))
    #expect(library.machines.isEmpty)
}
