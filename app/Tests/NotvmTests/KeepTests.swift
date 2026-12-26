import AppKit
import Foundation
import Testing

@testable import Notvm

/// That nothing of a person's is lost: disks, exports, saved states, the list itself. Every test has a library of its
/// own in a temporary folder, dummy disk files and, where a tool is needed, a script that stands in for `notvm`.
@MainActor
final class Keep {
    let folder: URL
    let library: Library
    var disks: URL { library.folder.appendingPathComponent("Disks") }

    init(_ name: String, machines: [Machine] = []) throws {
        // Tests run side by side, and another's notices are not to push this one's out before it looks for them.
        // Nor is one to go because its time is up before the test gets to look, on a Mac with much else to do.
        Notices.shared.most = .max
        Notices.shared.lapses = false
        folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("keep-\(name)-\(UUID().uuidString)").resolvingSymlinksInPath()
        let lib = folder.appendingPathComponent("lib")
        try FileManager.default.createDirectory(at: lib.appendingPathComponent("Disks"), withIntermediateDirectories: true)
        if !machines.isEmpty {
            try JSONEncoder().encode(machines).write(to: lib.appendingPathComponent("machines.json"))
        }
        setenv("NOTVM_LIBRARY", lib.path, 1)
        library = Library()
        library.moveToTrash = { try FileManager.default.removeItem(at: $0) }
    }

    deinit { try? FileManager.default.removeItem(at: folder) }

    /// A file holding `words`.
    @discardableResult
    func file(_ name: String, _ words: String = "disk", in place: URL? = nil) throws -> URL {
        let file = (place ?? folder).appendingPathComponent(name)
        try Data(words.utf8).write(to: file)
        return file
    }

    func read(_ path: String) -> String? { try? String(contentsOfFile: path, encoding: .utf8) }

    func listed(_ machine: Machine) -> Machine? { library.machines.first { $0.id == machine.id } }

    /// Add `machine` to the list.
    @discardableResult
    func add(_ machine: Machine) throws -> Machine {
        #expect(library.reinsert(machine, at: library.machines.count))
        return machine
    }

    /// Stand in for `notvm snapshot <disk> duplicate <to>`, failing for a source whose name has `failing` in it, and
    /// for `notvm img info`, which says a disk with "backed" in its name is on top of another.
    func fakeTool(failing: String = "no such disk") throws {
        let script = try file("notvm", """
            #!/bin/sh
            if [ "$1 $2" = "img create" ]; then echo new > "$3"; exit 0; fi
            if [ "$1" = img ]; then
                case "$3" in *backed*) echo "on top of: /somewhere";; *) echo "format: raw";; esac
                exit 0
            fi
            case "$2" in *"\(failing)"*) echo "notvm: the disk could not be copied" >&2; exit 1;; esac
            cp "$2" "$4"
            for kind in nvram tpm identity; do
                if [ -f "$2.$kind" ]; then cp "$2.$kind" "$4.$kind"; fi
            done
            """)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        library.binaryOverride = script
    }

    /// Every file under the library's disk folder.
    var inDisks: [String] { ((try? FileManager.default.contentsOfDirectory(atPath: disks.path)) ?? []).sorted() }
}

@MainActor @Test func aCopyHasASecondDiskOfItsOwn() async throws {
    let keep = try Keep("twin")
    try keep.fakeTool()
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.secondDisk = try keep.file("Debian data.ndisk", "mine", in: keep.disks).path
    try keep.file("a.img.setup", "cpus = 2\n")
    try keep.add(machine)
    let id = try #require(await keep.library.duplicateAnnounced(machine))
    let twin = try #require(keep.library.machines.first { $0.id == id })
    let second = try #require(twin.secondDisk)
    #expect(second != machine.secondDisk)
    #expect(second.hasSuffix("/Disks/Debian copy data.ndisk"))
    #expect(keep.read(second) == "mine")
    #expect(keep.read(twin.disk + ".setup") == "cpus = 2\n")
    #expect(keep.library.alsoUsingSecondDisk(of: twin).isEmpty)
    #expect(keep.listed(machine)?.secondDisk == machine.secondDisk)
}

@MainActor @Test func aCopyThatFailsPartwayLeavesNothing() async throws {
    let keep = try Keep("half")
    try keep.fakeTool(failing: "data")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.secondDisk = try keep.file("Debian data.ndisk", "mine", in: keep.disks).path
    try keep.add(machine)
    #expect(await keep.library.duplicate(machine) == nil)
    #expect(keep.inDisks == ["Debian data.ndisk"])
    #expect(keep.library.machines.count == 1)
    #expect(keep.library.problem?.contains("could not be copied") == true)
}

@MainActor @Test func aCopyOfAMacThatFailsPartwayLeavesNothing() async throws {
    let keep = try Keep("mac")
    let machine = Machine(name: "Mac", system: .macos, disk: try keep.file("m.img").path)
    try keep.file("m.img.aux")
    let unreadable = try keep.file("m.img.machine")
    try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: unreadable.path)
    try keep.add(machine)
    #expect(await keep.library.duplicate(machine) == nil)
    #expect(keep.inDisks.isEmpty)
    #expect(keep.library.machines.count == 1)
    #expect(keep.library.problem != nil)
}

@MainActor @Test func aSecondDiskFromElsewhereOrMissingIsLeftOutAndSaidSo() async throws {
    let keep = try Keep("outside")
    try keep.fakeTool()
    var machine = Machine(name: "Elsewhere \(UUID().uuidString.prefix(6))", system: .linux,
                          disk: try keep.file("a.img").path)
    machine.secondDisk = try keep.file("data.ndisk").path
    try keep.add(machine)
    let id = try #require(await keep.library.duplicateAnnounced(machine))
    #expect(keep.library.machines.first { $0.id == id }?.secondDisk == nil)
    #expect(keep.inDisks.count == 1)
    #expect(Notices.shared.items.contains {
        $0.text == "Made “\(machine.name) copy” without its second disk, which is outside notvm’s library"
    })

    machine.secondDisk = keep.disks.appendingPathComponent("unplugged.ndisk").path
    keep.library.update(machine)
    _ = try #require(await keep.library.duplicateAnnounced(machine))
    #expect(Notices.shared.items.contains {
        $0.text == "Made “\(machine.name) copy 2” without its second disk, which is missing"
    })
}

@MainActor @Test func machinesThatAlreadyShareASecondDiskAreNamed() throws {
    let keep = try Keep("shared")
    var first = Machine(name: "A", system: .linux, disk: try keep.file("a.img").path)
    first.secondDisk = try keep.file("A data.ndisk", in: keep.disks).path
    var second = Machine(name: "B", system: .linux, disk: try keep.file("b.img").path)
    second.secondDisk = keep.disks.path + "/./A data.ndisk"
    try keep.add(first)
    try keep.add(second)
    #expect(keep.library.alsoUsingSecondDisk(of: first).map(\.name) == ["B"])
    #expect(keep.library.alsoUsingSecondDisk(of: second).map(\.name) == ["A"])
    // By way of a link to the folder it is the same disk, which is not to go to the Trash with one of them.
    let link = keep.folder.appendingPathComponent("link")
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: keep.disks)
    second.secondDisk = link.appendingPathComponent("A data.ndisk").path
    keep.library.update(second)
    #expect(keep.library.alsoUsingSecondDisk(of: first).map(\.name) == ["B"])
}

/// Looking for a free name once never came back: a `for` with a `where` goes on through every number. The limit is for
/// that alone, and leaves room for the other tests that have the main actor first on a busy Mac.
@MainActor @Test(.timeLimit(.minutes(10))) func aSecondDiskIsMadeUnderANameThatIsFree() async throws {
    let keep = try Keep("make")
    try keep.fakeTool()
    let machine = try keep.add(Machine(name: "a/b", system: .linux, disk: try keep.file("a.img").path))
    keep.library.addSecondDisk(to: machine, gigabytes: 1)
    while keep.library.busy.contains(machine.id) { try await Task.sleep(for: .milliseconds(10)) }
    keep.library.addSecondDisk(to: machine, gigabytes: 1)
    while keep.library.busy.contains(machine.id) { try await Task.sleep(for: .milliseconds(10)) }
    #expect(keep.inDisks == ["a-b data 2.ndisk", "a-b data.ndisk"])
    #expect(keep.listed(machine)?.secondDisk?.hasSuffix("/a-b data 2.ndisk") == true)
}

@MainActor @Test func anExportThatFailsLeavesTheOldFileAndSaysNothing() async throws {
    let keep = try Keep("old")
    let disk = try keep.file("a.img")
    let machine = try keep.add(Machine(name: "Kept \(UUID().uuidString.prefix(6))", system: .linux, disk: disk.path))
    let file = try keep.file("backup.notvm", "the old export")
    try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: disk.path)
    await keep.library.exportAnnounced(machine, to: file)
    #expect(keep.read(file.path) == "the old export")
    #expect(keep.library.problem?.hasSuffix("The file already there was not changed.") == true)
    #expect(!Notices.shared.items.contains { $0.text == "Exported “\(machine.name)”" })

    try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: disk.path)
    keep.library.problem = nil
    await keep.library.exportAnnounced(machine, to: file)
    #expect(keep.library.problem == nil)
    #expect(keep.read(file.path) != "the old export")
    #expect(Notices.shared.items.contains { $0.text == "Exported “\(machine.name)”" })
}

@Test func aFullDiskIsSaidAndSoIsThatTheOldExportIsThere() {
    let full = Library.exportFailure("A", saying: "tar: Write error: No space left on device", keeping: true)
    #expect(full == "There is not enough room to export “A”. The file already there was not changed.")
    #expect(Library.exportFailure("A", saying: "tar: boom", keeping: false) == "Could not export “A”: Tar: boom.")
}

@Test func aFullVolumeIsSaidWhateverTheSystemCallsIt() {
    let posix = NSError(domain: NSPOSIXErrorDomain, code: Int(ENOSPC))
    let wrapped = NSError(domain: NSCocoaErrorDomain, code: NSFileWriteUnknownError, userInfo: [NSUnderlyingErrorKey: posix])
    for error in [CocoaError(.fileWriteOutOfSpace), posix, wrapped] as [Error] {
        #expect(Library.exportFailure("A", error, keeping: false) == "There is not enough room to export “A”.")
    }
    #expect(!Library.saysFull(CocoaError(.fileWriteNoPermission)))
}

@MainActor @Test func aLogThatCannotBeMadeForWantOfRoomIsSaidSo() throws {
    let keep = try Keep("nolog")
    let id = UUID()
    #expect(keep.library.cannotLog(id) { _ in throw CocoaError(.fileWriteOutOfSpace) }
        == "There is no room left for its log. Free up some space, then try again.")
    #expect(keep.library.cannotLog(id) { _ in throw CocoaError(.fileWriteNoPermission) }.hasPrefix("Cannot write "))
}

@MainActor @Test func anExportAndImportCarryTheSecondDiskAndWhoTheMachineIs() async throws {
    let keep = try Keep("trip")
    try keep.fakeTool()
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img", "system").path)
    machine.secondDisk = try keep.file("Debian data.ndisk", "data", in: keep.disks).path
    machine.identity = Identity(model: "Dell XPS 15")
    machine.stealth = true
    try keep.file("a.img.identity", "00000000000000aa\n")
    try keep.file("a.img.fingerprint", "fingers")
    try keep.file("a.img.setup", "cpus = 1\nsecure-boot = true\nnic = \"usb\"\n")
    try keep.add(machine)
    let file = keep.folder.appendingPathComponent("debian.notvm")
    #expect(await keep.library.export(machine, to: file))

    let id = try #require(await keep.library.importMachine(from: file))
    let copy = try #require(keep.library.machines.first { $0.id == id })
    #expect(copy.disk.hasPrefix(keep.disks.path + "/"))
    #expect(keep.read(copy.disk) == "system")
    #expect(keep.read(copy.disk + ".identity") == "00000000000000aa\n")
    #expect(keep.read(copy.disk + ".fingerprint") == "fingers")
    #expect(keep.read(copy.disk + ".setup") == "cpus = 1\nsecure-boot = true\n")
    let second = try #require(copy.secondDisk)
    #expect(second != machine.secondDisk && second.hasPrefix(keep.disks.path + "/"))
    #expect(keep.read(second) == "data")
    // What it is started with is what the original was.
    let arguments = copy.arguments(firmware: "f", capture: "c")
    #expect(arguments.contains("--stealth") && arguments.contains(second))
    #expect(copy.identity == Identity(model: "Dell XPS 15"))
}

/// An archive made by hand, as a hostile one is.
@MainActor private func archive(_ keep: Keep, second: String, link: String? = nil) throws -> URL {
    let staging = keep.folder.appendingPathComponent("staging-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
    var settings = Machine(name: "Odd", system: .linux, disk: "d.img")
    settings.secondDisk = second
    try JSONEncoder().encode(settings).write(to: staging.appendingPathComponent(Library.exportedSettings))
    try keep.file("d.img", in: staging)
    if let link {
        try FileManager.default.createSymbolicLink(atPath: staging.appendingPathComponent(second).path,
                                                   withDestinationPath: link)
    } else if !second.contains("/") {
        try keep.file(second, in: staging)
    }
    let file = keep.folder.appendingPathComponent("odd-\(UUID().uuidString).notvm")
    let tar = Process()
    tar.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
    tar.arguments = ["-c", "-f", file.path, "-C", staging.path, "."]
    try tar.run()
    tar.waitUntilExit()
    return file
}

@MainActor @Test func anArchiveWithASecondDiskThatLeadsElsewhereIsRefused() async throws {
    let keep = try Keep("hostile")
    try keep.fakeTool()
    let outside = try keep.file("outside", "precious")
    for file in [
        try archive(keep, second: "data.img", link: outside.path),
        try archive(keep, second: "../outside"),
        try archive(keep, second: outside.path),
        try archive(keep, second: "backed.ndisk"),
        try archive(keep, second: "D.IMG"),
        try archive(keep, second: "d.img.nvram"),
    ] {
        keep.library.problem = nil
        #expect(await keep.library.importMachine(from: file) == nil)
        #expect(keep.library.problem != nil)
    }
    #expect(keep.library.machines.isEmpty)
    #expect(keep.inDisks.isEmpty)
    #expect(keep.read(outside.path) == "precious")
}

@MainActor @Test func anExportSaysWhatItCannotTake() async throws {
    let keep = try Keep("warn")
    try keep.fakeTool()
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.secondDisk = try keep.file("Debian data.ndisk", in: keep.disks).path
    try keep.add(machine)
    #expect(keep.library.exportWarnings(for: machine).isEmpty)

    machine.secondDisk = try keep.file("elsewhere.img").path
    machine.identity = Identity(serial: "typed")
    try keep.file("a.img.suspend")
    #expect(keep.library.exportWarnings(for: machine) == [
        "The saved state is not included. The machine will start as if its power had been cut.",
        "The second disk at \((machine.secondDisk! as NSString).abbreviatingWithTildeInPath) is not included.",
        "This machine uses its own hardware names. The copy may see different hardware.",
    ])
    // Nothing the warnings are about goes into the file.
    let file = keep.folder.appendingPathComponent("warn.notvm")
    #expect(await keep.library.export(machine, to: file))
    let id = try #require(await keep.library.importMachine(from: file))
    let copy = try #require(keep.library.machines.first { $0.id == id })
    #expect(copy.secondDisk == nil && !keep.library.isSuspended(copy))
}

@MainActor @Test func anExportNamesSnapshotsTheSharedFolderAndTheNetwork() throws {
    let keep = try Keep("warn-more")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.share = "/Users/somebody/private"
    machine.reach = .machines
    // A folder with nothing left in it is not worth a word.
    let snapshots = URL(fileURLWithPath: machine.disk + ".snapshots")
    try FileManager.default.createDirectory(at: snapshots, withIntermediateDirectories: false)
    #expect(keep.library.exportWarnings(for: machine).count == 2)
    try keep.file("clean", in: snapshots)
    #expect(keep.library.exportWarnings(for: machine) == [
        "Snapshots are not included.",
        "The shared folder /Users/somebody/private is not shared by the copy.",
        "This machine is on the private network. The copy starts offline, until Offline is turned off for it.",
    ])
}

@Test func onlyWhatIsUnderstoodOfTheSetupChoicesIsKept() {
    func kept(_ text: String) -> String? { SetupChoices.cleaned(text, cores: 4, memoryMB: 8192) }
    #expect(kept("# a comment\ncpus = 900\nmem = 999999\ntpm = false\nboot-order = [\"usb\", \"disk\"]\n")
            == "boot-order = [\"usb\", \"disk\"]\ncpus = 4\nmem = 8192\ntpm = false\n")
    // A card named here would turn the network back on for a machine set to be offline.
    #expect(kept("nic = \"intel\"\n") == nil)
    #expect(kept("nic = \"none\"\n") == "nic = \"none\"\n")
    #expect(kept("cpus = 2\nshare = /Users\n") == nil)
    #expect(kept("boot-order = [\"usb\", \"usb\"]\n") == nil)
    #expect(kept("cpus = -1\n") == nil)
    #expect(kept("") == nil)
}

/// A machine posed as running for a minute, with a record of having been started with one processor more than it now
/// says, as when its settings were changed while it ran.
@MainActor private func posedRun(_ keep: Keep) throws -> Machine {
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.cpus = 2
    try keep.add(machine)
    var started = machine
    started.cpus = 3
    try JSONEncoder().encode(started).write(to: record(keep, machine))
    keep.library.stillLife = true
    keep.library.launch = { _, _ in true }
    keep.library.pose(machine.id, Library.Pose(running: true, since: Date(timeIntervalSinceNow: -60)))
    return machine
}

@MainActor private func record(_ keep: Keep, _ machine: Machine) -> URL {
    keep.library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json")
}

@MainActor @Test func aRunThatSuspendsKeepsItsHardware() throws {
    let keep = try Keep("sleep")
    let machine = try posedRun(keep)
    try keep.file("a.img.suspend")
    keep.library.ended(machine.id, status: 0)
    #expect(keep.listed(machine)?.cpus == 3)
    #expect(Library.exists(record(keep, machine)))
}

@MainActor @Test func aMachineSuspendedFromTheCommandLineKeepsItsHardwareToo() throws {
    let keep = try Keep("ctl")
    let machine = try posedRun(keep)
    try keep.file("a.img.suspend")
    // Two answers missed: it has stopped, and no process of the app's said so.
    keep.library.apply([:])
    keep.library.apply([:])
    #expect(!keep.library.running.contains(machine.id))
    #expect(keep.listed(machine)?.cpus == 3)
}

@MainActor @Test func aRunThatEndsWithoutASavedStateDropsItsRecord() throws {
    let keep = try Keep("off")
    let machine = try posedRun(keep)
    // Held, as by a machine too busy to answer: not yet.
    let held = open(machine.disk, O_RDONLY)
    #expect(flock(held, LOCK_EX) == 0)
    keep.library.ended(machine.id, status: 0)
    #expect(Library.exists(record(keep, machine)))
    // Unlocked and not only closed: a program another test started meanwhile may still hold a copy of the descriptor.
    flock(held, LOCK_UN)
    close(held)
    keep.library.ended(machine.id, status: 0)
    #expect(!Library.exists(record(keep, machine)))
    #expect(keep.listed(machine)?.cpus == 2)
}

@MainActor @Test func aResumeThatFailsOffersTheOldSettingsAndAppliesNoneByItself() throws {
    let keep = try Keep("resume")
    let machine = try posedRun(keep)
    let state = try keep.file("a.img.suspend")
    // Saved before this run began.
    try FileManager.default.setAttributes([.modificationDate: Date(timeIntervalSinceNow: -3600)],
                                          ofItemAtPath: state.path)
    keep.library.ended(machine.id, status: 1)
    #expect(keep.listed(machine)?.cpus == 2)
    #expect(keep.library.problemResume == machine.id)
    keep.library.resumeAsSuspended(machine.id)
    #expect(keep.listed(machine)?.cpus == 3)
    keep.library.problem = "something else"
    #expect(keep.library.problemResume == nil)
}

@MainActor @Test func aSnapshotsNameIsTheSameWhateverTheMacsCalendarAndDigitsAre() {
    let formatter = AutoSnapshots.formatter()
    #expect(formatter.locale.identifier == "en_US_POSIX")
    #expect(formatter.calendar.identifier == .gregorian)
    let name = AutoSnapshots.name(.scheduled, at: Date(timeIntervalSince1970: 1_800_000_000))
    #expect(name.allSatisfy(\.isASCII) && name.hasPrefix("auto-2027-01-"))
}

@MainActor @Test func aSnapshotAPersonTakesIsNamedTheSameWay() async throws {
    let keep = try Keep("named")
    let machine = try keep.add(Machine(name: "m", system: .linux, disk: try keep.file("a.img").path))
    let script = try keep.file("notvm", "#!/bin/sh\n[ \"$3\" = save ] && echo \"$4\" >> \"$2.saved\"\necho\n")
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
    keep.library.binaryOverride = script
    let before = AutoSnapshots.formatter().string(from: Date(timeIntervalSinceNow: -1))
    await keep.library.takeSnapshot(of: machine)
    let after = AutoSnapshots.formatter().string(from: Date(timeIntervalSinceNow: 1))
    let name = try #require(keep.read(machine.disk + ".saved")).trimmingCharacters(in: .newlines)
    #expect(name >= before && name <= after)
}

@MainActor @Test func oneEntryThatCannotBeReadDoesNotEmptyTheList() throws {
    let good = [Machine(name: "A", system: .linux, disk: "/a.img"), Machine(name: "B", system: .windows, disk: "/b.img")]
    var entries = try #require(JSONSerialization.jsonObject(with: JSONEncoder().encode(good)) as? [[String: Any]])
    var odd = entries[0]
    odd["system"] = "beos"
    entries.insert(odd, at: 1)
    let original = try JSONSerialization.data(withJSONObject: entries)
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("keep-list-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    try original.write(to: folder.appendingPathComponent("machines.json"))
    setenv("NOTVM_LIBRARY", folder.path, 1)
    let library = Library()

    #expect(library.machines.map(\.name) == ["A", "B"])
    let names = try FileManager.default.contentsOfDirectory(atPath: folder.path)
    let copy = try #require(names.first { $0.hasPrefix("machines-unreadable-") })
    #expect(try Data(contentsOf: folder.appendingPathComponent(copy)) == original)
    #expect(library.problem == "One machine could not be read. The rest are here, and the old list is at \(library.folder.appendingPathComponent(copy).path).")

    // Each save keeps the list it replaced.
    let before = try Data(contentsOf: folder.appendingPathComponent("machines.json"))
    library.rename(library.machines[0].id, to: "Renamed")
    #expect(try Data(contentsOf: folder.appendingPathComponent("machines.json.bak")) == before)
}

@MainActor @Test func movingADiskToTheTrashTakesTheSecondOneTheAppMade() throws {
    let keep = try Keep("trash")
    var machine = Machine(name: "A", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    machine.secondDisk = try keep.file("A data.ndisk", in: keep.disks).path
    try keep.file("A data.ndisk.identity", in: keep.disks)
    try keep.add(machine)
    #expect(Warnings.removalMessage(of: machine, in: keep.library).hasSuffix("Its second disk goes to the Trash too."))
    keep.library.remove(machine.id, trash: true)
    #expect(keep.inDisks.isEmpty)
}

@MainActor @Test func aSecondDiskThatIsSharedOrFromElsewhereStays() throws {
    let keep = try Keep("stay")
    var shared = Machine(name: "A", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    shared.secondDisk = try keep.file("A data.ndisk", in: keep.disks).path
    var other = Machine(name: "B", system: .linux, disk: try keep.file("b.img", in: keep.disks).path)
    other.secondDisk = shared.secondDisk
    var outside = Machine(name: "C", system: .linux, disk: try keep.file("c.img", in: keep.disks).path)
    outside.secondDisk = try keep.file("mine.img").path
    for machine in [shared, other, outside] { try keep.add(machine) }
    #expect(!Warnings.removalMessage(of: shared, in: keep.library).contains("second disk"))
    keep.library.remove(shared.id, trash: true)
    keep.library.remove(outside.id, trash: true)
    #expect(keep.inDisks == ["A data.ndisk", "b.img"])
    #expect(FileManager.default.fileExists(atPath: outside.secondDisk!))
}

/// An old snapshot that cannot be let go of does not make the new one a failure.
@MainActor @Test func aSnapshotThatIsTakenIsNotAFailureWhenAnOldOneCannotBeDeleted() async throws {
    let keep = try Keep("prune")
    let machine = try keep.add(Machine(name: "m", system: .linux, disk: try keep.file("a.img").path))
    // More than are ever kept, so that there is always one to let go of.
    let old = (1...12).map { "auto-2026-01-\(String(format: "%02d", $0))_10.00.00-scheduled" }.joined(separator: " ")
    let script = try keep.file("notvm", """
        #!/bin/sh
        case "$3" in
            list) for name in \(old); do echo "$name"; done;;
            delete) echo "$4" >> "$2.deleted"; echo "notvm: cannot delete it" >&2; exit 1;;
        esac
        """)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
    keep.library.binaryOverride = script
    var said: [String] = []
    #expect(await keep.library.autoSnapshot(machine, .scheduled, quietly: { said.append($0) }))
    #expect(keep.read(machine.disk + ".deleted") != nil)
    #expect(said.isEmpty && keep.library.problem == nil)
}

@MainActor @Test func aRemovedMachinesDisksStayForUndo() throws {
    let keep = try Keep("removed")
    var first = Machine(name: "A", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    first.secondDisk = try keep.file("shared data.ndisk", in: keep.disks).path
    var second = Machine(name: "B", system: .linux, disk: try keep.file("b.img", in: keep.disks).path)
    second.secondDisk = first.secondDisk
    var third = Machine(name: "C", system: .linux, disk: try keep.file("c.img", in: keep.disks).path)
    third.secondDisk = first.disk
    try keep.add(first)
    try keep.add(third)
    let removed = try #require(keep.library.removeKeepingDisk(first.id))
    // A's disk is C's second disk.
    keep.library.remove(third.id, trash: true)
    #expect(removed.canBeRestored)
    // And the data disk A had is not only B's to take along.
    try keep.add(second)
    keep.library.remove(second.id, trash: true)
    #expect(keep.inDisks == ["a.img", "shared data.ndisk"])
}

@MainActor @Test func aSecondDiskThatIsARemovedMachinesDiskKeepsItFromTheTrash() throws {
    let keep = try Keep("lent")
    let first = Machine(name: "A", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    var second = Machine(name: "B", system: .linux, disk: try keep.file("b.img", in: keep.disks).path)
    second.secondDisk = first.disk
    try keep.add(second)
    try keep.add(first)
    // B, which has A's disk too, is taken off first; then A with its disk.
    _ = try #require(keep.library.removeKeepingDisk(second.id))
    keep.library.remove(first.id, trash: true)
    #expect(keep.inDisks == ["a.img", "b.img"])
}
