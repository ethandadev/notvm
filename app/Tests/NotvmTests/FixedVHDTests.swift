import Foundation
import Testing

@testable import Notvm

/// A fixed VHD of `disk` bytes: the disk, then the footer, which is all that says what it is.
private func fixed(_ disk: Int, kind: UInt8 = 2, size: Int? = nil) -> Data {
    var footer = [UInt8](repeating: 0, count: 512)
    footer.replaceSubrange(0..<8, with: Array("conectix".utf8))
    footer.replaceSubrange(48..<56, with: withUnsafeBytes(of: UInt64(size ?? disk).bigEndian) { Array($0) })
    footer[63] = kind
    let sum = ~footer.reduce(UInt32(0)) { $0 + UInt32($1) }
    footer.replaceSubrange(64..<68, with: withUnsafeBytes(of: sum.bigEndian) { Array($0) })
    return Data(count: disk) + Data(footer)
}

/// A library with a stand-in engine that writes down what it is asked, and can start a machine.
@MainActor private final class Bench {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("vhd-\(UUID().uuidString)")
    let library: Library

    init() throws {
        for path in ["target/release/notvm", "artifacts/notvm-efi.fd"] {
            let file = dir.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data("#!/bin/sh\necho \"$@\" >> \"\(dir.path)/args\"\nexit 0\n".utf8).write(to: file)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        }
        setenv("NOTVM_LIBRARY", dir.path, 1)
        setenv("NOTVM_ROOT", dir.path, 1)
        library = Library()
        unsetenv("NOTVM_ROOT")
    }

    deinit { try? FileManager.default.removeItem(at: dir) }

    func file(_ name: String, _ data: Data) throws -> URL {
        let file = dir.appendingPathComponent(name)
        try data.write(to: file)
        return file
    }

    var asked: String { (try? String(contentsOf: dir.appendingPathComponent("args"), encoding: .utf8)) ?? "" }

    /// Start `machine` and wait for the stand-in to end: the arguments it was given.
    func start(_ machine: Machine) async throws -> [String]? {
        #expect(library.start(machine))
        let arguments = library.processes[machine.id]?.arguments
        for _ in 0..<3000 where library.processes[machine.id] != nil { try await Task.sleep(for: .milliseconds(10)) }
        return arguments
    }
}

@Test func onlyAFooterThatFitsTheFileMakesItAFixedVHD() throws {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("fixed-\(UUID().uuidString).img")
    defer { try? FileManager.default.removeItem(at: file) }
    try fixed(4096).write(to: file)
    #expect(Library.isForeign(file))
    // Another kind, another size, a sum that is not its own: what a raw disk may hold at its end.
    var damaged = fixed(4096)
    damaged[4096 + 100] = 1
    for data in [fixed(4096, kind: 3), fixed(4096, size: 2048), damaged] {
        try data.write(to: file)
        #expect(!Library.isForeign(file))
    }
}

@Test @MainActor func aMachineThatRanFromAFixedVHDStartsWithTheArgumentsItHad() async throws {
    let bench = try Bench()
    let disk = try bench.file("a.img", Data(count: 1 << 20))
    let second = try bench.file("b.vhd", Data(count: 1 << 20))
    var machine = Machine(name: "m", system: .linux, disk: disk.path)
    machine.secondDisk = second.path
    bench.library.machines = [machine]
    let raw = try #require(await bench.start(machine))
    try fixed(1 << 20).write(to: disk)
    try fixed(1 << 20).write(to: second)
    let footed = try await bench.start(machine)
    _ = try bench.file("a.img.suspend", Data([1]))
    let suspended = try await bench.start(machine)
    #expect(footed == raw && suspended == raw)
    #expect(bench.library.problem == nil)
}

@Test @MainActor func aDiskThatAMachineHasRunFromIsAddedWhereItLies() async throws {
    let bench = try Bench()
    for state in ["nvram", "tpm", "suspend", "snapshots"] {
        let disk = try bench.file("\(state).img", fixed(4096))
        _ = try bench.file("\(state).img.\(state)", Data([1]))
        #expect(bench.library.use(disk: disk))
        #expect(bench.library.machines.last?.disk == disk.path && bench.asked == "")
    }
    // An identity alone does not show a run.
    let made = try bench.file("made.img", fixed(4096))
    _ = try bench.file("made.img.identity", Data([1]))
    #expect(Library.isForeign(made))
}

@Test @MainActor func aFixedVHDThatHasRunIsStillTriedOutOnACopyThatSaysSo() async throws {
    let bench = try Bench()
    bench.library.moveToTrash = { try FileManager.default.removeItem(at: $0) }
    bench.library.launch = { _, _ in true }
    let exists = { FileManager.default.fileExists(atPath: $0) }
    let ran = try bench.file("ran.img", fixed(4096))
    _ = try bench.file("ran.img.nvram", Data([1]))
    let plain = try bench.file("plain.img", Data(count: 4096))
    _ = try bench.file("plain.img.nvram", Data([1]))
    for (image, footed) in [(ran, true), (plain, false)] {
        for kept in [false, true] {
            let id = try #require(await bench.library.tryOut(image))
            var machine = try #require(bench.library.machines.first { $0.id == id })
            let copy = try #require(machine.installer)
            // The engine goes by what is beside the drive it is given.
            #expect(copy != image.path && exists(copy + ".nvram") == footed)
            if kept {
                machine.disposable = false
                bench.library.update(machine)
                bench.library.remove(id, trash: true)
            } else {
                bench.library.ended(id, status: 0)
            }
            #expect(bench.library.machines.isEmpty && !exists(copy) && !exists(copy + ".nvram"))
        }
        #expect(exists(image.path) && exists(image.path + ".nvram"))
    }
}

@Test @MainActor func theRefusalOfAFirstDiskSaysWhatToDoInTheApp() throws {
    let line = "notvm: /x/a.img is a VHD image, which cannot be used as a disk as it is (writing to it as a raw one "
        + "would destroy it); copy the disk out of it into one of notvm's with `notvm img import <image> "
        + "<new disk.img>`, and start from that copy\n"
    let said = try #require(Library.reason(in: line))
    #expect(said.contains("remove this machine from the list, then drop the file") && !said.contains("img import"))
}

@Test @MainActor func aFixedVHDThatIsNewlyChosenIsNotWrittenToAsARawDisk() async throws {
    let bench = try Bench()
    var machine = Machine(name: "m", system: .linux, disk: "/x/a.img")
    for name in ["b.img", "b.vhd"] {
        let file = try bench.file(name, fixed(4096))
        bench.library.problem = nil
        bench.library.secondDisk(file, for: &machine)
        #expect(machine.secondDisk == nil && bench.library.problem?.contains("img import") == true)
        bench.library.problem = nil
        bench.library.installer(file, for: &machine)
        #expect(machine.installer == nil && bench.library.problem?.contains("img import") == true)
    }
    // One that a machine lists is left alone; one that is new is copied by the import.
    let listed = try bench.file("listed.img", fixed(4096))
    machine.disk = listed.path
    bench.library.machines = [machine]
    #expect(bench.library.use(disk: listed) && bench.library.machines.count == 1)
    #expect(bench.asked == "")
    let new = try bench.file("new.img", fixed(4096))
    #expect(bench.library.use(disk: new))
    for _ in 0..<3000 where !bench.asked.contains("img import") { try await Task.sleep(for: .milliseconds(10)) }
    #expect(bench.asked.contains("img import \(new.path) "))
}
