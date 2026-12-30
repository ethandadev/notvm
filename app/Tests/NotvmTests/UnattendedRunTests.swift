import Foundation
import Testing
@testable import Notvm

/// A machine whose installer is at work, with the drive of its answers made and, if `done`, marked.
@MainActor
private func installing(_ name: String, done: Bool) throws -> (keep: Keep, machine: Machine, drive: URL) {
    let keep = try Keep(name)
    var machine = Machine(name: name, system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    machine.installer = try keep.file("debian.iso").path
    try keep.add(machine)
    var bytes = AnswerDrive.image(files: [("preseed.cfg", Data("d-i\n".utf8))])
    if done {
        let at = DebianAnswers.doneSector * 512
        bytes.replaceSubrange(at..<at + DebianAnswers.done.utf8.count, with: DebianAnswers.done.utf8)
    }
    let drive = Unattended.drive(of: machine.id, in: keep.library.folder)
    try bytes.write(to: drive)
    return (keep, machine, drive)
}

@MainActor @Test func aFinishedInstallLosesItsDriveAndItsInstaller() throws {
    let (keep, machine, drive) = try installing("done", done: true)
    #expect(keep.library.finishInstall(machine.id))
    #expect(!FileManager.default.fileExists(atPath: drive.path))
    #expect(keep.listed(machine)?.installer == nil)
}

@MainActor @Test func anInstallThatStoppedLosesItsDriveAndKeepsItsInstaller() throws {
    let (keep, machine, drive) = try installing("stopped", done: false)
    #expect(keep.library.finishInstall(machine.id))
    #expect(!FileManager.default.fileExists(atPath: drive.path))
    #expect(keep.listed(machine)?.installer == machine.installer)
    #expect(!keep.library.finishInstall(machine.id))
}

/// Said in a sentence that stays until it is read, and the installer stays in the machine.
@MainActor @Test func anInstallTheWatcherGaveUpSaysWhy() throws {
    let (keep, machine, drive) = try installing("given-up", done: false)
    var bytes = try Data(contentsOf: drive)
    let at = DebianAnswers.doneSector * 512
    let words = Data("\(DebianAnswers.failed) disk\n".utf8)
    bytes.replaceSubrange(at..<at + words.count, with: words)
    try bytes.write(to: drive)
    #expect(keep.library.finishInstall(machine.id))
    #expect(keep.library.problem == Unattended.words(of: .disk, for: machine.name))
    #expect(!FileManager.default.fileExists(atPath: drive.path))
    #expect(keep.listed(machine)?.installer == machine.installer)
}

/// It wakes with the drive plugged in, so the drive stays for it.
@MainActor @Test func aSuspendedInstallKeepsItsDrive() throws {
    let (keep, machine, drive) = try installing("asleep", done: false)
    try Data([0]).write(to: URL(fileURLWithPath: Library.savedState(of: machine.disk)))
    keep.library.sweepAnswers()
    #expect(FileManager.default.fileExists(atPath: drive.path))
}

@MainActor @Test func theSweepTakesLeftDrivesAndLeavesTheOnesAboutToStart() throws {
    let (keep, machine, drive) = try installing("sweep", done: false)
    Unattended.prepared.insert(machine.id)
    let orphan = Unattended.drive(of: UUID(), in: keep.library.folder)
    try Data().write(to: orphan)
    keep.library.sweepAnswers()
    #expect(FileManager.default.fileExists(atPath: drive.path))
    #expect(!FileManager.default.fileExists(atPath: orphan.path))
    Unattended.prepared.remove(machine.id)
    keep.library.sweepAnswers()
    #expect(!FileManager.default.fileExists(atPath: drive.path))
}

@Test func theDriveIsPluggedInBeforeTheInstaller() {
    let drive = URL(fileURLWithPath: "/x/answers.img")
    #expect(Unattended.adding(drive, to: ["--disk", "d", "--usb-image", "i.iso"])
        == ["--disk", "d", "--usb-image", "/x/answers.img", "--usb-image", "i.iso"])
    #expect(Unattended.adding(nil, to: ["--usb-image", "i"]) == ["--usb-image", "i"])
    #expect(Unattended.adding(drive, to: ["--disk", "d"]) == ["--disk", "d"])
}

/// From an image with the files a Debian installer's has, made here.
@Test func theDriveIsMadeFromTheImageAndReadByNobodyElse() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("iso-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: folder) }
    let tree = folder.appendingPathComponent("tree")
    for (path, words) in [(".disk/id/ab12-cd", ""), ("EFI/boot/bootaa64.efi", "shim"), ("EFI/boot/grubaa64.efi", "grub")] {
        let file = tree.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(words.utf8).write(to: file)
    }
    let image = folder.appendingPathComponent("debian.iso")
    let pack = try Process.run(URL(fileURLWithPath: "/usr/bin/bsdtar"), arguments: [
        "-cf", image.path, "--format=iso9660", "--options=rockridge", "-C", tree.path, ".disk", "EFI",
    ])
    pack.waitUntilExit()
    let parts = try Unattended.parts(of: image)
    #expect(parts.media == "ab12-cd")
    #expect(parts.shim == Data("shim".utf8))
    let drive = folder.appendingPathComponent("answers.img")
    let answers = DebianAnswers(account: Account(fullName: "A", userName: "a", password: "p"), desktop: .xfce)
    try Unattended.write(answers, installing: image, to: drive)
    let mode = try FileManager.default.attributesOfItem(atPath: drive.path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
    // No backup takes the drive, also one written over a drive that was there before.
    #expect(try image.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup == false)
    let length = answers.drive(media: parts.media, shim: parts.shim, grub: parts.grub).count
    for _ in 0..<2 {
        let made = URL(fileURLWithPath: drive.path)
        #expect(try made.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup == true)
        #expect(try Data(contentsOf: drive).count == length)
        try Data("old".utf8).write(to: drive)
        try Unattended.write(answers, installing: image, to: drive)
    }
    #expect(throws: Unattended.Failure.self) { try Unattended.parts(of: drive) }
}
