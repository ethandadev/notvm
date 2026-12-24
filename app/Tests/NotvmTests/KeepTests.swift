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
        $0.text == "Made “\(machine.name) copy” without its second disk, which is missing"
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
}

/// Looking for a free name once never came back: a `for` with a `where` goes on through every number.
@MainActor @Test(.timeLimit(.minutes(1))) func aSecondDiskIsMadeUnderANameThatIsFree() async throws {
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
