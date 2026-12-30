import Foundation
import Testing

@testable import Notvm

/// A library of its own, with a shell script for notvm that writes down its arguments and its standard input, and
/// passwords that are neither asked on screen nor kept in the Keychain.
@MainActor private final class Fixture {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("encryption-\(UUID().uuidString)")
    let library: Library
    var kept: [UUID: String] = [:]
    var keptSecond: [UUID: String] = [:]
    var asked = 0
    /// The disk the question for a new password last named.
    var changed: String?
    /// The Keychain accounts that were to be forgotten.
    var forgotten: [String] = []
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
            askChange: { [unowned self] in changed = $1; return ("old password", "new password") })
        library.diskSecrets.savedSecond = { [unowned self] in keptSecond[$0] }
        library.diskSecrets.saveSecond = { [unowned self] in keptSecond[$0] = $1; return true }
        library.diskSecrets.askNew = { [unowned self] _ in DiskLock(password: "second password", remember: remember) }
        library.diskSecrets.forget = { [unowned self] in forgotten.append($0) }
        // Never the user's own.
        library.moveToTrash = { try FileManager.default.removeItem(at: $0) }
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

@Test @MainActor func aMachineRunningWithAnEncryptedSecondDiskKeepsNoPictureThoughItIsDetached() async throws {
    let fixture = try Fixture()
    var machine = Machine(name: "m", system: .linux, disk: "/x/a.img")
    machine.secondDisk = "/x/b.nenc"
    fixture.library.machines = [machine]
    fixture.library.noteLaunch(of: machine)
    machine.secondDisk = nil
    fixture.library.machines = [machine]
    let picture = fixture.library.picture(of: machine.id)
    try FileManager.default.createDirectory(at: picture.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data([1]).write(to: picture)
    #expect(fixture.library.exportedPicture(of: machine, in: fixture.dir) == [])
    fixture.library.ended(machine.id, status: 0)
    #expect(!FileManager.default.fileExists(atPath: picture.path))
}

@Test @MainActor func aPasswordThatIsNotOneLineReachesNoProgram() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    try FileManager.default.removeItem(at: fixture.dir.appendingPathComponent("args"))
    for bad in ["old\nwhoami", "old\rwhoami", String(repeating: "a", count: 1025)] {
        let said = await DiskPassword.feed(fixture.library.binary, ["img", "passwd"], [bad, "new password"])
        #expect(said?.0 != 0 && said?.1.contains("line break") == true)
        fixture.library.diskSecrets.askChange = { _, _ in (bad, "new password") }
        fixture.library.problem = nil
        await fixture.library.changePassword(machine)
        #expect(fixture.library.problem?.contains("line break") == true)
    }
    #expect(fixture.text("args") == "")
}

@Test @MainActor func thePicturesOfFurtherMonitorsLeftLyingAboutAreSweptToo() throws {
    let fixture = try Fixture()
    let machine = Machine(name: "m", system: .linux, disk: "/x/a.nenc")
    let left = ["", ".1", ".3"].map {
        FileManager.default.temporaryDirectory.appendingPathComponent("notvm-look-\(machine.id.uuidString)\($0).png")
    }
    for file in left { try Data([1]).write(to: file) }
    fixture.library.discardLeftPictures(of: machine)
    #expect(left.allSatisfy { !FileManager.default.fileExists(atPath: $0.path) })
}

@Test @MainActor func aSavedPasswordThatFailsForOneDiskIsStillUsedForTheOther() throws {
    let fixture = try Fixture()
    var machine = Machine(name: "m", system: .linux, disk: "/x/a.nenc")
    machine.secondDisk = "/x/b.nenc"
    fixture.library.machines = [machine]
    (fixture.kept[machine.id], fixture.keptSecond[machine.id]) = ("first kept", "second kept")
    let log = fixture.library.log(of: machine.id)
    try FileManager.default.createDirectory(at: log.deletingLastPathComponent(), withIntermediateDirectories: true)
    try "notvm: /x/b.nenc: wrong password, or the disk's header was changed or damaged\n"
        .write(to: log, atomically: true, encoding: .utf8)
    fixture.library.loadConsole(machine.id)
    fixture.library.ended(machine.id, status: 1)
    #expect(fixture.library.diskPassword(for: machine, unattended: true) == "first kept")
    #expect(fixture.library.diskPassword(for: machine, unattended: true, second: true) == nil)
}

@Test @MainActor func aSavedPasswordGoesWhenItsDiskDoes() async throws {
    let fixture = try Fixture()
    var machine = try #require(await fixture.make())
    let second = "\(machine.id.uuidString).second"
    machine.secondDisk = fixture.dir.appendingPathComponent("b.nenc").path
    fixture.library.update(machine)
    #expect(fixture.forgotten == [])
    machine.secondDisk = nil
    fixture.library.update(machine)
    #expect(fixture.forgotten == [second])
    fixture.forgotten = []
    // Kept disks keep their passwords.
    let kept = try #require(await fixture.make())
    fixture.library.remove(kept.id)
    #expect(fixture.forgotten == [])
    machine.secondDisk = fixture.library.disks.appendingPathComponent("b.nenc").path
    fixture.library.update(machine)
    try Data().write(to: URL(fileURLWithPath: try #require(machine.secondDisk)))
    fixture.library.remove(machine.id, trash: true)
    #expect(fixture.forgotten == [machine.id.uuidString, second])
}

@Test @MainActor func theFingerprintFilesPutAsideGoWithTheDiskAndStayWithAKeptOne() async throws {
    let fixture = try Fixture()
    for trash in [false, true] {
        let machine = try #require(await fixture.make())
        let aside = [".fingerprint.unreadable", ".fingerprint.unreadable-2"].map { machine.disk + $0 }
        let other = machine.disk + ".fingerprint.unreadableness"
        for file in aside + [other] { try Data([1]).write(to: URL(fileURLWithPath: file)) }
        fixture.library.remove(machine.id, trash: trash)
        #expect(aside.allSatisfy { FileManager.default.fileExists(atPath: $0) != trash })
        #expect(FileManager.default.fileExists(atPath: other))
    }
}

@Test @MainActor func aSecondDiskIsNotMadeForAMachineThatChangedWhileItsPasswordWasAsked() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    var changed = machine
    changed.secondDisk = "/x/chosen-meanwhile.img"
    fixture.library.diskSecrets.askNew = { [unowned library = fixture.library] _ in
        library.update(changed)
        return DiskLock(password: "second password", remember: true)
    }
    await fixture.library.addEncryptedSecondDisk(to: machine, gigabytes: 1)?.value
    #expect(fixture.library.machines.first?.secondDisk == "/x/chosen-meanwhile.img" && fixture.keptSecond.isEmpty)
}

@Test @MainActor func aPictureWrittenAfterItWasGivenUpIsDeletedLater() async throws {
    let fixture = try Fixture()
    let machine = Machine(name: "m", system: .linux, disk: "/x/a.nenc")
    fixture.library.machines = [machine]
    fixture.library.running = [machine.id]
    fixture.library.control = { _, _, _ in nil }
    let file = fixture.dir.appendingPathComponent("look.png")
    #expect(await fixture.library.screens(of: machine, width: 0, into: file, within: 1) == nil)
    let late = { () throws -> Bool in
        try Data([1]).write(to: file)
        fixture.library.sweepLateShots()
        return FileManager.default.fileExists(atPath: file.path)
    }
    #expect(try !late())
    #expect(try !late())
    fixture.library.running = []
    #expect(try !late())
    // Forgotten after the end.
    #expect(try late())
}

@Test @MainActor func aPictureAskedForAgainUnderTheSameNameIsNotDeletedOnceItIsAnswered() async throws {
    let fixture = try Fixture()
    let machine = Machine(name: "m", system: .linux, disk: "/x/a.nenc")
    fixture.library.machines = [machine]
    fixture.library.running = [machine.id]
    let file = fixture.dir.appendingPathComponent("look.png")
    fixture.library.control = { _, _, _ in nil }
    _ = await fixture.library.screens(of: machine, width: 0, into: file, within: 1)
    fixture.library.control = { _, _, _ in try? Data([1]).write(to: file); return "ok" }
    _ = await fixture.library.screens(of: machine, width: 0, into: file, within: 1)
    try Data([1]).write(to: file)
    fixture.library.sweepLateShots()
    #expect(FileManager.default.fileExists(atPath: file.path))
}

@Test func theSizeOfAnEncryptedDiskIsReadFromItsHeader() throws {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("size-\(UUID().uuidString).nenc")
    defer { try? FileManager.default.removeItem(at: file) }
    var header = Data(count: 64)
    withUnsafeBytes(of: UInt64(64 << 30).littleEndian) { header.replaceSubrange(32..<40, with: $0) }
    try header.write(to: file)
    #expect(DiskSpace(file.path)?.size == 64 << 30)
}

@Test @MainActor func anEncryptedSecondDiskIsMadeAndItsPasswordIsItsOwn() async throws {
    let fixture = try Fixture()
    let made = try #require(await fixture.make(remember: true))
    fixture.remember = true
    await fixture.library.addEncryptedSecondDisk(to: made, gigabytes: 64)?.value
    let machine = try #require(fixture.library.machines.first { $0.id == made.id })
    let second = try #require(machine.secondDisk)
    #expect(second.hasSuffix(".nenc") && second != machine.disk)
    #expect(fixture.text("args").hasSuffix("img create --encrypt \(second) --size 64 --password-stdin\n"))
    #expect(fixture.text("input") == "first password\nsecond password\n")
    #expect(fixture.kept == [machine.id: "first password"] && fixture.keptSecond == [machine.id: "second password"])
    #expect(try !String(contentsOf: fixture.library.store, encoding: .utf8).contains("second password"))
    #expect(fixture.library.diskPassword(for: machine, unattended: true, second: true) == "second password")
    #expect(DiskPassword.hidesScreen(machine))
    var plain = machine
    (plain.disk, plain.secondDisk) = ("/x/a.img", second)
    #expect(DiskPassword.hidesScreen(plain))
}

@Test @MainActor func anEncryptedDiskCanBeChosenAsTheSecondOne() throws {
    let fixture = try Fixture()
    var machine = Machine(name: "m", system: .linux, disk: "/x/a.img")
    fixture.library.secondDisk(URL(fileURLWithPath: "/x/b.nenc"), for: &machine)
    #expect(machine.secondDisk == "/x/b.nenc" && fixture.library.problem == nil)
    // Asked for by the file's name, and kept apart from the first disk's, once it has opened the disk.
    fixture.remember = true
    #expect(fixture.library.diskPassword(for: machine, unattended: false, second: true) == "typed password")
    #expect(fixture.keptSecond.isEmpty)
}

@Test @MainActor func anEncryptedSecondDiskBesideAPlainFirstOneIsNeverSuspendedOrForked() async throws {
    let fixture = try Fixture()
    var machine = Machine(name: "m", system: .linux, disk: "/x/a.img")
    #expect(Library.whyNeverSaved(machine) == nil && Library.canSuspend(machine))
    machine.secondDisk = "/x/b.nenc"
    let why = try #require(Library.whyNeverSaved(machine))
    #expect(why.hasPrefix("This machine cannot be suspended or forked") && !Library.canSuspend(machine))
    fixture.library.machines = [machine]
    fixture.library.running = [machine.id]
    #expect(fixture.library.whyNotForked(machine.id) == why)
    #expect(await fixture.library.suspendAndWait(machine.id) == false)
    #expect(fixture.library.problem?.contains(why) == true && fixture.library.suspending.isEmpty)
    var sealed = machine
    sealed.disk = "/x/a.nenc"
    #expect(Library.whyNeverSaved(sealed) == nil && Library.canSuspend(sealed))
}

@Test @MainActor func changingThePasswordNamesTheDiskWhereTwoAreEncrypted() async throws {
    let fixture = try Fixture()
    var machine = try #require(await fixture.make())
    await fixture.library.changePassword(machine)
    #expect(fixture.changed == nil)
    machine.secondDisk = "/x/b.nenc"
    await fixture.library.changePassword(machine)
    #expect(fixture.changed == (machine.disk as NSString).lastPathComponent)
}

@Test func theStartOfALogSaysWhetherFingerprintsWereForgotten() throws {
    let log = FileManager.default.temporaryDirectory.appendingPathComponent("forgot-\(UUID().uuidString).log")
    defer { try? FileManager.default.removeItem(at: log) }
    #expect(!Library.forgotFingerprints(inLog: log))
    try "x\n[notvm] the machine has forgotten its fingerprints, add them again: it is damaged; kept\nlater\n"
        .write(to: log, atomically: true, encoding: .utf8)
    #expect(Library.forgotFingerprints(inLog: log))
    try "guest$ echo [notvm] the machine has forgotten its fingerprints\n".write(to: log, atomically: true, encoding: .utf8)
    #expect(!Library.forgotFingerprints(inLog: log))
}

@Test @MainActor func noPictureOfAnEncryptedMachinesScreenIsKept() async throws {
    let fixture = try Fixture()
    let machine = try #require(await fixture.make())
    let picture = fixture.library.picture(of: machine.id)
    try Data([1]).write(to: picture)
    fixture.library.keepPicture(for: machine, with: "s")
    #expect(!FileManager.default.fileExists(atPath: SnapshotPictures.folder(disk: machine.disk).path))
    fixture.library.discardPicture(picture, of: machine)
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
