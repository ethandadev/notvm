import AppKit
import Testing

@testable import Notvm

// Orders of events in which a machine, its disk or the list was once lost.

/// Turning "Discard changes" off keeps a machine made to try an image in. Turning it on again, for any later run, is not
/// to make it one that is deleted when it is off.
@MainActor @Test func aThrowawayMachineThatWasKeptStaysKept() throws {
    let keep = try Keep("kept")
    var machine = Machine(name: "Trying x", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    (machine.throwaway, machine.disposable) = (true, true)
    try keep.add(machine)
    machine.disposable = false
    keep.library.update(machine)
    // The page may still hold the machine as it was.
    machine.disposable = true
    keep.library.update(machine)
    for _ in 0..<12 { keep.library.apply([:]) }
    #expect(keep.listed(machine)?.disposable == true)
    #expect(keep.inDisks == ["a.img"])
}

/// A library as 0.9.0 left it: a trial that was kept and used, with the mark still on it, and its changes set to be
/// discarded or not. Nothing of it goes on the first start or after.
@MainActor @Test(arguments: [nil, false, true] as [Bool?]) func aMachineKeptByAnEarlierVersionStaysKept(discards: Bool?) throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("kept-\(UUID().uuidString)")
    let disk = folder.appendingPathComponent("Disks/a.img")
    try FileManager.default.createDirectory(at: disk.deletingLastPathComponent(), withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    try Data("a system".utf8).write(to: disk)
    let id = UUID()
    let flag = discards.map { "\"disposable\": \($0)," } ?? ""
    try Data("""
        [{"acceleration": false, "cpus": 4, "disk": "\(disk.path)", \(flag) "graphics": true, "height": 1200,
          "id": "\(id.uuidString)", "memoryGB": 4, "name": "Trying debian", "sound": true, "system": "Linux",
          "throwaway": true, "width": 1920}]
        """.utf8).write(to: folder.appendingPathComponent("machines.json"))
    setenv("NOTVM_LIBRARY", folder.path, 1)
    let library = Library()
    library.moveToTrash = { try FileManager.default.removeItem(at: $0) }
    var machine = try #require(library.machines.first)
    for _ in 0..<12 { library.apply([:]) }
    machine.disposable = true
    library.update(machine)
    for _ in 0..<12 { library.apply([:]) }
    library.ended(id, status: 0)
    #expect(library.machines.first?.isThrowaway == false)
    #expect(try String(contentsOf: disk, encoding: .utf8) == "a system")
}

/// An empty disk of a gigabyte, as a trial has.
@MainActor private func trial(_ keep: Keep) throws -> Machine {
    let id = try #require(keep.library.create(name: "Trying x", system: .linux, gigabytes: 1, installer: nil, model: nil))
    var machine = try #require(keep.library.machines.first { $0.id == id })
    (machine.throwaway, machine.disposable) = (true, true)
    keep.library.remove(id)
    return try keep.add(machine)
}

@MainActor @Test(arguments: [false, true]) func anUntouchedTrialIsStillThrownAway(noTrash: Bool) throws {
    let keep = try Keep("trial")
    var trashed: [String] = []
    keep.library.moveToTrash = {
        if noTrash { throw CocoaError(.featureUnsupported) }
        trashed.append($0.lastPathComponent)
        try FileManager.default.removeItem(at: $0)
    }
    let machine = try trial(keep)
    // As a run in a window leaves it.
    try Data().write(to: URL(fileURLWithPath: machine.disk + ".window"))
    trashed = []
    #expect(keep.library.isUntouchedTrial(machine))
    for _ in 0..<12 { keep.library.apply([:]) }
    #expect(keep.library.machines.isEmpty && keep.inDisks.isEmpty)
    // Deleted, as the app says: in the Trash they would only pile up, each as large as a disk.
    #expect(trashed.isEmpty)
}

@MainActor @Test(arguments: ["snapshots", "name", "disk", "settings", "colour", "symbol", "port", "user", "suspend",
                              "mac rule", "quiet", "full screen", "immersive", "immersion"]) func aTrialThatMayBeMoreIsKept(sign: String) throws {
    let keep = try Keep("doubt")
    var machine = try trial(keep)
    try JSONEncoder().encode(machine).write(
        to: keep.library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json"))
    switch sign {
    case "snapshots":
        try FileManager.default.createDirectory(atPath: machine.disk + ".snapshots", withIntermediateDirectories: true)
    case "name": machine.name = "Work"
    case "settings": machine.cpus += 1
    case "colour": machine.accent = "teal"
    case "symbol": machine.glyph = "flask"
    case "port": machine.advanced.forward = "2222:22"
    case "user": machine.sshUser = "debian"
    case "suspend": machine.autoSuspend = .init()
    case "mac rule": machine.macSuspend = .init()
    case "quiet": machine.notifyWhenQuiet = 5
    case "full screen": machine.fullScreen = true
    case "immersive": machine.immersive = true
    case "immersion": machine.immersion = .init()
    default: try Data("a system".utf8).write(to: URL(fileURLWithPath: machine.disk))
    }
    keep.library.update(machine)
    for _ in 0..<12 { keep.library.apply([:]) }
    #expect(keep.listed(machine)?.isThrowaway == false)
    #expect(FileManager.default.fileExists(atPath: machine.disk))
}

/// The stick a trial was started from is a copy the machine could write to. Once kept, it is not deleted for good.
@MainActor @Test func theStickOfAKeptTrialGoesToTheTrash() throws {
    let keep = try Keep("stick")
    var trashed: [String] = []
    keep.library.moveToTrash = { trashed.append($0.lastPathComponent) }
    try FileManager.default.createDirectory(at: keep.library.throwaways, withIntermediateDirectories: true)
    var machine = Machine(name: "A", system: .linux, disk: try keep.file("a.img").path)
    machine.installer = try keep.file("stick.img", in: keep.library.throwaways).path
    try keep.add(machine)
    keep.library.remove(machine.id)
    #expect(trashed == ["stick.img"])
}

/// A copy, and one put back in the list, are not to carry the mark either.
@MainActor @Test func aCopyDoesNotCarryTheMark() async throws {
    let keep = try Keep("mark")
    try keep.fakeTool()
    let id = try #require(await keep.library.duplicate(try trial(keep)))
    let twin = try #require(keep.library.machines.first { $0.id == id })
    #expect(twin.throwaway == nil && twin.disposable == nil)
    var kept = Machine(name: "B", system: .linux, disk: try keep.file("b.img").path)
    kept.throwaway = true
    try keep.add(kept)
    #expect(keep.listed(kept)?.throwaway == nil)
}

/// Two crashes of its own turn a machine's 3D off, and those of the machine it was copied from are not its own.
@MainActor @Test func aCopyDoesNotCarryTheCrashesOfThe3DRenderer() async throws {
    let keep = try Keep("crashes")
    try keep.fakeTool()
    var machine = Machine(name: "A", system: .linux, disk: try keep.file("a.img").path)
    machine.rendererCrashes = 1
    try keep.add(machine)
    let id = try #require(await keep.library.duplicate(machine))
    let twin = try #require(keep.library.machines.first { $0.id == id })
    #expect(twin.rendererCrashes == nil && keep.listed(machine)?.rendererCrashes == 1)
}

/// The library folder may be a link to a drive that is not plugged in yet, as when the app opens at login.
@MainActor @Test func aListOnADriveThatIsAwayIsNotWrittenOver() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("away-\(UUID().uuidString)")
    let (link, drive) = (folder.appendingPathComponent("lib"), folder.appendingPathComponent("drive"))
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: drive)
    setenv("NOTVM_LIBRARY", link.path, 1)
    let library = Library()
    #expect(library.problem != nil)
    try FileManager.default.createDirectory(at: drive, withIntermediateDirectories: true)
    let list = try JSONEncoder().encode([Machine(name: "A", system: .linux, disk: "/a.img")])
    try list.write(to: drive.appendingPathComponent("machines.json"))
    let disk = folder.appendingPathComponent("b.img")
    try Data("disk".utf8).write(to: disk)
    library.add(disk: disk)
    #expect(try Data(contentsOf: drive.appendingPathComponent("machines.json")) == list)
}

/// A machine that is too busy to answer looks as if it were off.
@MainActor @Test func aDiskInUseIsNotMovedToTheTrash() throws {
    let keep = try Keep("held")
    let machine = try keep.add(Machine(name: "A", system: .linux, disk: try keep.file("a.img", in: keep.disks).path))
    let held = open(machine.disk, O_RDONLY)
    defer { close(held) }
    #expect(flock(held, LOCK_EX) == 0)
    keep.library.remove(machine.id, trash: true)
    #expect(keep.inDisks == ["a.img"])
    #expect(keep.listed(machine) != nil && keep.library.problem != nil)
}

@MainActor @Test func aDiskThatIsAnotherMachinesSecondOneIsNotMovedToTheTrash() throws {
    let keep = try Keep("lent")
    let machine = try keep.add(Machine(name: "A", system: .linux, disk: try keep.file("a.img", in: keep.disks).path))
    var other = Machine(name: "B", system: .linux, disk: try keep.file("b.img", in: keep.disks).path)
    other.secondDisk = keep.disks.path + "/./a.img"
    try keep.add(other)
    #expect(!keep.library.owns(machine))
    keep.library.remove(machine.id, trash: true)
    #expect(keep.inDisks == ["a.img", "b.img"])
}

/// Two machines of one name, copied at once: the copy that fails must take away only what it made itself.
/// The Mac's usual volume takes names that differ only in case for one file.
@MainActor @Test(arguments: [["Same", "Same"], ["Work", "work"]])
func twoCopiesOfOneNameAtOnceKeepTheirSecondDisks(names: [String]) async throws {
    let keep = try Keep("race")
    let script = try keep.file("notvm", """
        #!/bin/sh
        sleep 0.3
        if [ -e "$4" ]; then echo "notvm: $4 already exists" >&2; exit 1; fi
        cp "$2" "$4"
        """)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
    keep.library.binaryOverride = script
    var pair: [Machine] = []
    for (name, called) in zip(["a", "b"], names) {
        var machine = Machine(name: called, system: .linux, disk: try keep.file("\(name).img").path)
        machine.secondDisk = try keep.file("\(name) data.ndisk", in: keep.disks).path
        pair.append(try keep.add(machine))
    }
    let (a, b) = (pair[0], pair[1])
    async let first = keep.library.duplicate(a)
    async let second = keep.library.duplicate(b)
    let made = await [first, second]
    #expect(!made.contains(nil))
    for twin in keep.library.machines {
        #expect(twin.secondDisk.map(FileManager.default.fileExists(atPath:)) == true)
    }
}

/// The settings a suspended machine is started with again are its hardware, never that its changes are thrown away.
@MainActor @Test func resumingAsSuspendedDoesNotThrowChangesAway() throws {
    let keep = try Keep("again")
    var machine = Machine(name: "A", system: .linux, disk: try keep.file("a.img").path)
    machine.cpus = 2
    try keep.add(machine)
    var started = machine
    (started.cpus, started.disposable) = (3, true)
    try JSONEncoder().encode(started).write(
        to: keep.library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json"))
    keep.library.launch = { _, _ in true }
    keep.library.resumeAsSuspended(machine.id)
    #expect(keep.listed(machine)?.cpus == 3)
    #expect(keep.listed(machine)?.disposable != true)
}

/// HFS+ and ExFAT have no empty parts of a file that take no room: a trial's new disk takes all of its own there.
@MainActor @Test(arguments: [false, true]) func aTrialIsThrownAwayWhereAnEmptyDiskTakesRoom(writtenSince: Bool) async throws {
    let keep = try Keep("full")
    keep.library.launch = { _, _ in true }
    let id = try #require(await keep.library.tryOut(try keep.file("x.iso")))
    let disk = try #require(keep.library.machines.first).disk
    let made = try #require(try FileManager.default.attributesOfItem(atPath: disk)[.modificationDate] as? Date)
    let file = try FileHandle(forWritingTo: URL(fileURLWithPath: disk))
    try file.write(contentsOf: Data(count: 4096))
    try file.close()
    try FileManager.default.setAttributes(
        [.modificationDate: writtenSince ? made + 60 : made], ofItemAtPath: disk)
    keep.library.ended(id, status: 0)
    #expect(keep.library.machines.isEmpty != writtenSince)
    #expect(FileManager.default.fileExists(atPath: disk) == writtenSince)
}

/// Each trial would otherwise leave its last screen, some megabytes of it, in memory until the app quits.
@MainActor @Test func theLastPictureOfARemovedMachineIsLetGo() throws {
    let keep = try Keep("picture")
    let machine = try keep.add(Machine(name: "A", system: .linux, disk: "/nowhere/a.img"))
    weak var shown: NSImage?
    try autoreleasepool {
        let drawn = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 4, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
            isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        keep.library.showPicture(drawn.representation(using: .png, properties: [:]), of: machine.id)
        shown = keep.library.pictures[machine.id]
        #expect(shown != nil)
        keep.library.keepPicture(nil, of: machine.id)
        keep.library.remove(machine.id)
    }
    #expect(shown == nil)
}
