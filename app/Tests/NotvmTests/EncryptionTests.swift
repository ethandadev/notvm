import Foundation
import Testing

@testable import Notvm

/// A library of its own, with a shell script for notvm that writes down its arguments and its standard input, and
/// passwords that are neither asked on screen nor kept in the Keychain.
@MainActor private final class Fixture {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("encryption-\(UUID().uuidString)")
    let library: Library
    var kept: [UUID: String] = [:]
    var asked = 0
    var remember = false

    init(status: Int = 0, complaint: String = "") throws {
        setenv("NOTVM_LIBRARY", dir.path, 1)
        library = Library()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let tool = dir.appendingPathComponent("notvm")
        try """
            #!/bin/sh
            echo "$@" >> "\(dir.path)/args"
            cat >> "\(dir.path)/input"
            case "$2" in create) : > "$4" ;; esac
            echo "\(complaint)" >&2
            exit \(status)
            """.write(to: tool, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: tool.path)
        library.binaryOverride = tool
        library.diskSecrets = DiskSecrets(
            saved: { [unowned self] in kept[$0] },
            save: { [unowned self] in kept[$0] = $1; return true },
            ask: { [unowned self] _ in asked += 1; return ("typed password", remember) },
            askChange: { _ in ("old password", "new password") })
    }

    deinit { try? FileManager.default.removeItem(at: dir) }

    func text(_ name: String) -> String {
        (try? String(contentsOf: dir.appendingPathComponent(name), encoding: .utf8)) ?? ""
    }

    func make(remember: Bool = false) async -> Machine? {
        let id = await library.createEncrypted(name: "m", system: .linux, gigabytes: 1, installer: nil,
                                               password: "first password", remember: remember)
        return library.machines.first { $0.id == id }
    }
}

@Test @MainActor func aNewEncryptedDiskGetsItsPasswordOnStandardInputOnly() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    #expect(machine.disk.hasSuffix(".nenc") && machine.diskBytes == nil)
    #expect(fixture.text("args") == "img create --encrypt \(machine.disk) --size 2 --password-stdin\n")
    #expect(fixture.text("input") == "first password\n")
    #expect(fixture.kept.isEmpty, "kept only if asked")
    let list = try String(contentsOf: fixture.library.store, encoding: .utf8)
    #expect(!list.contains("first password"))
    let remembered = try #require(await fixture.make(remember: true))
    #expect(fixture.kept == [remembered.id: "first password"])
}

@Test @MainActor func aDiskThatCannotBeMadeIsNotListed() async throws {
    let fixture = try Fixture(status: 1, complaint: "notvm: no room")
    #expect(await fixture.make(remember: true) == nil)
    #expect(fixture.library.machines.isEmpty && fixture.kept.isEmpty)
    #expect(fixture.library.problem?.contains("No room.") == true)
}

@Test @MainActor func thePasswordIsAskedForUnlessItWasKeptAndNeverWhenNobodyIsThere() throws {
    let fixture = try Fixture()
    let machine = Machine(name: "m", system: .linux, disk: "/x/a.nenc")
    #expect(fixture.library.diskPassword(for: machine, unattended: true) == nil)
    #expect(fixture.asked == 0 && fixture.library.problem != nil)
    #expect(fixture.library.diskPassword(for: machine, unattended: false) == "typed password")
    #expect(fixture.asked == 1)
    fixture.kept[machine.id] = "kept password"
    #expect(fixture.library.diskPassword(for: machine, unattended: true) == "kept password")
    #expect(fixture.asked == 1)
}

@Test @MainActor func changingThePasswordSendsBothOnStandardInputAndKeepsWhatWasKept() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make(remember: true))
    try FileManager.default.removeItem(at: fixture.dir.appendingPathComponent("input"))
    await fixture.library.changePassword(machine)
    #expect(fixture.text("args").hasSuffix("img passwd \(machine.disk) --password-stdin\n"))
    #expect(fixture.text("input") == "old password\nnew password\n")
    #expect(fixture.kept == [machine.id: "new password"])
}

@Test func whatCanBeADisksPassword() {
    #expect(DiskPassword.refusal("eight ch", again: "eight ch") == nil)
    #expect(DiskPassword.refusal("seven c", again: "seven c") != nil)
    #expect(DiskPassword.refusal("two\nlines here", again: "two\nlines here") != nil)
    #expect(DiskPassword.refusal(String(repeating: "a", count: 1025), again: "") != nil)
    #expect(DiskPassword.refusal("eight ch", again: "eight cH") != nil)
    #expect(DiskPassword.isWrong("Wrong password, or the disk's header was changed or damaged."))
    #expect(!DiskPassword.isWrong(nil))
    #expect(Library.copiedEnding(of: "/x/a.nenc") == "nenc" && Library.copiedEnding(of: "/x/a.ndisk") == "ndisk")
    #expect(Library.copiedEnding(of: "/x/a.raw") == "img")
}

@Test @MainActor func aSavedPasswordThatDoesNotOpenTheDiskIsKeptAndAnotherAskedFor() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make(remember: true))
    let log = fixture.library.log(of: machine.id)
    try FileManager.default.createDirectory(at: log.deletingLastPathComponent(), withIntermediateDirectories: true)
    try "notvm: Wrong password, or the disk's header was changed or damaged.\n"
        .write(to: log, atomically: true, encoding: .utf8)
    fixture.library.loadConsole(machine.id)
    fixture.library.ended(machine.id, status: 1)
    #expect(fixture.kept == [machine.id: "first password"])
    fixture.remember = true
    #expect(fixture.library.diskPassword(for: machine, unattended: false) == "typed password")
    #expect(fixture.asked == 1)
    #expect(fixture.kept == [machine.id: "first password"], "not before it has opened the disk")
    fixture.library.opened(machine.id)
    #expect(fixture.kept == [machine.id: "typed password"])
    #expect(fixture.library.diskPassword(for: machine, unattended: true) == "typed password")
}

@Test @MainActor func thePasswordOfASuspendedMachineIsNotChanged() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    #expect(fixture.library.canChangePassword(machine))
    try Data().write(to: URL(fileURLWithPath: Library.savedState(of: machine.disk)))
    #expect(!fixture.library.canChangePassword(machine))
}

@Test @MainActor func aPasswordThatIsNotOneLineReachesNoProgram() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    try FileManager.default.removeItem(at: fixture.dir.appendingPathComponent("args"))
    for bad in ["old\nmore", "old\rmore", String(repeating: "a", count: 1025)] {
        let said = await DiskPassword.feed(fixture.library.binary, ["img", "passwd"], [bad, "new password"])
        #expect(said?.0 != 0 && said?.1.contains("line break") == true)
        fixture.library.diskSecrets.askChange = { _ in (bad, "new password") }
        fixture.library.problem = nil
        await fixture.library.changePassword(machine)
        #expect(fixture.library.problem?.contains("line break") == true)
    }
    #expect(fixture.text("args") == "")
}

@Test func theSizeOfAnEncryptedDiskIsReadFromItsHeader() throws {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("size-\(UUID().uuidString).nenc")
    defer { try? FileManager.default.removeItem(at: file) }
    var header = Data(count: 64)
    withUnsafeBytes(of: UInt64(64 << 30).littleEndian) { header.replaceSubrange(32..<40, with: $0) }
    try header.write(to: file)
    #expect(DiskSpace(file.path)?.size == 64 << 30)
}

@Test @MainActor func anEncryptedDiskIsNotASecondDisk() async throws {
    let fixture = try Fixture()
    var machine = try #require(await fixture.make())
    fixture.library.secondDisk(URL(fileURLWithPath: "/x/b.nenc"), for: &machine)
    #expect(machine.secondDisk == nil && fixture.library.problem != nil)
    fixture.library.problem = nil
    machine.secondDisk = "/x/b.nenc"
    #expect(!fixture.library.start(machine))
    #expect(fixture.library.problem?.contains("b.nenc") == true)
}

@Test @MainActor func noPictureOfAnEncryptedMachinesScreenIsKept() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    let picture = fixture.library.picture(of: machine.id)
    try Data([1]).write(to: picture)
    fixture.library.keepPicture(for: machine, with: "s")
    #expect(!FileManager.default.fileExists(atPath: SnapshotPictures.folder(disk: machine.disk).path))
    DiskPassword.discardPicture(picture, of: machine.disk)
    #expect(!FileManager.default.fileExists(atPath: picture.path))
}

@Test @MainActor func aPasswordTypedToGrowADiskIsKeptIfAsked() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    fixture.remember = true
    await fixture.library.growEncrypted(machine, toGigabytes: 2)?.value
    #expect(fixture.kept == [machine.id: "typed password"])
}

@Test func theEndingOfAnEncryptedDiskIsKeptHoweverItIsWritten() {
    #expect(Library.ending(of: "/d/Work.NENC") == "nenc")
    #expect(["a.img", "a.raw", "a.ndisk", "a.vhd", "a"].map(Library.ending(of:)) == ["img", "raw", "ndisk", "img", "img"])
}

@Test @MainActor func aPictureThatCameTooLateGoesWhenTheMachineEnds() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    let picture = fixture.library.picture(of: machine.id)
    try Data([1]).write(to: picture)
    fixture.library.ended(machine.id, status: 0)
    #expect(!FileManager.default.fileExists(atPath: picture.path))
}

@Test @MainActor func picturesAnAppThatQuitLeftOfAnEncryptedMachineGo() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    let temporary = FileManager.default.temporaryDirectory
    let left = [fixture.library.picture(of: machine.id)] + ["dock", "float", "look"].map {
        temporary.appendingPathComponent("notvm-\($0)-\(machine.id.uuidString).png")
    }
    for file in left { try Data([1]).write(to: file) }
    setenv("NOTVM_LIBRARY", fixture.dir.path, 1)
    let next = Library()
    #expect(next.machines.contains { $0.id == machine.id })
    #expect(!left.contains { FileManager.default.fileExists(atPath: $0.path) })
    // One this app did not start, seen running and then gone.
    next.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
    for file in left { try Data([1]).write(to: file) }
    next.apply([:])
    next.apply([:])
    #expect(!left.contains { FileManager.default.fileExists(atPath: $0.path) })
}

/// An encrypted machine through an export and an import with notvm itself, which has to be built first:
///
///     NOTVM_CLI=$PWD/../target/debug/notvm swift test --filter anExportedEncryptedMachineOpens
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_CLI"]?.isEmpty == false))
@MainActor func anExportedEncryptedMachineOpensWithItsPasswordOnly() async throws {
    let fixture = try Fixture()
    let program = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_CLI"] ?? "")
    fixture.library.binaryOverride = program
    let machine = try #require(await fixture.make())
    let file = fixture.dir.appendingPathComponent("m.notvm")
    // As it may be left on the drive by a picture taken before.
    try Data("what was on the screen".utf8).write(to: fixture.library.picture(of: machine.id))
    #expect(await fixture.library.export(machine, to: file))
    let id = try #require(await fixture.library.importMachine(from: file))
    let copy = try #require(fixture.library.machines.first { $0.id == id })
    #expect(copy.disk.hasSuffix(".nenc"))
    let archive = try Data(contentsOf: file)
    #expect(archive.range(of: Data("what was on the screen".utf8)) == nil)
    #expect(archive.range(of: Data("first password".utf8)) == nil)
    let wrong = await DiskPassword.feed(
        program, ["img", "passwd", copy.disk, "--password-stdin"], ["not the password", "second password"])
    #expect(wrong?.0 != 0 && DiskPassword.isWrong(wrong?.1))
    let right = await DiskPassword.feed(
        program, ["img", "passwd", copy.disk, "--password-stdin"], ["first password", "second password"])
    #expect(right?.0 == 0)
}
