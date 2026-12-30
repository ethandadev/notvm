import CryptoKit
import Foundation
import SwiftUI
import Testing
@testable import Notvm

/// The sheet's own button, from a press to the command the machine is started with.
///
/// With `NOTVM_SETUP_LAB` naming a folder in the lab, the same press installs Debian for real: the program standing in
/// for `notvm` runs the engine without a window, and the test waits while the app's own code carries the installation
/// to the installed system's first start. The variables:
/// - `NOTVM_SETUP_ENGINE`: the engine; `NOTVM_SETUP_FIRMWARE`: the firmware; `NOTVM_SETUP_IMAGE`: the installer image
/// - `NOTVM_SETUP_GUARD`, if set: a program that says of a disk and its size whether a machine may start
/// - a program named `before` in the lab folder, if any, is run with the engine's arguments, to make a case fail
/// - `NOTVM_SETUP_PASSWORD_FILE`: a file holding the password of this throwaway machine
private enum Lab {
    static let environment = ProcessInfo.processInfo.environment
    static var folder: URL? { environment["NOTVM_SETUP_LAB"].map { URL(fileURLWithPath: $0) } }
}

/// The stand-in: it keeps what a machine was started with, and the answer drive as it was then. In the lab it goes on
/// to run the engine, with no window, two processors and the lab's firmware.
private func standIn(keeping folder: URL, engine: String?, firmware: String?) -> String {
    let run = engine.map { engine in
        """
        args=(); skip=
        for a in "$@"; do
          if [ -n "$skip" ]; then
            case $skip in --firmware) a='\(firmware ?? "")';; --cpus) a=2;; --mem) a=4096;; esac
            [ "$skip" = --title ] || args+=("$a")
            skip=; continue
          fi
          case $a in
            --window) continue;;
            --title) skip=$a; continue;;
            --firmware|--cpus|--mem) skip=$a;;
          esac
          args+=("$a")
          [ "$prev" = --disk ] && disk=$a
          [ "$prev" = --profile ] && profile=$a
          prev=$a
        done
        if [ -x '\(folder.path)/before' ]; then '\(folder.path)/before' "${args[@]}" || exit 4; fi
        # What the guest will see, which is the profile's to say: the guard is told that, not how long the file is.
        bytes=$(sed -n 's/^disk_bytes = //p' "$profile" 2>/dev/null)
        if [ -n "$NOTVM_SETUP_GUARD" ]; then until "$NOTVM_SETUP_GUARD" "$disk" ${bytes:-500107862016}; do sleep 30; done; fi
        exec nice -n 15 '\(engine)' "${args[@]}" $(cat '\(folder.path)/extra' 2>/dev/null)
        """
    } ?? "exit 0"
    return """
        #!/bin/bash
        if [ "$1" = img ] && [ "$2" = create ]; then \(engine.map { "exec '\($0)' \"$@\"" } ?? "echo new > \"$3\"; exit 0"); fi
        case $1 in --*) ;; *) \(engine.map { "exec '\($0)' \"$@\"" } ?? "exit 0");; esac
        n=1; while [ -e '\(folder.path)'/argv.$n ]; do n=$((n+1)); done
        printf '%s\\n' "$@" > '\(folder.path)'/argv.$n
        for a in "$@"; do case $a in *.answers.img) cp -p "$a" '\(folder.path)'/drive.tmp && mv '\(folder.path)'/drive.tmp '\(folder.path)'/drive.$n;; esac; done
        \(run)

        """
}

@Test(.timeLimit(.minutes(150))) @MainActor func theSheetsButtonStartsTheInstallerWithItsAnswers() async throws {
    let lab = Lab.folder
    let folder = lab ?? FileManager.default.temporaryDirectory
        .appendingPathComponent("setup-\(UUID().uuidString)").resolvingSymlinksInPath()
    let kept = folder.appendingPathComponent("lib")
    try FileManager.default.createDirectory(at: kept.appendingPathComponent("Installers"), withIntermediateDirectories: true)
    defer { if lab == nil { try? FileManager.default.removeItem(at: folder) } }
    let password = try lab == nil ? "Made-up-4-the-test"
        : String(contentsOfFile: Lab.environment["NOTVM_SETUP_PASSWORD_FILE"]!, encoding: .utf8)
            .trimmingCharacters(in: .newlines)

    Notices.shared.most = .max
    Notices.shared.lapses = false
    // The app looks for its firmware before it starts anything.
    try FileManager.default.createDirectory(at: folder.appendingPathComponent("artifacts"), withIntermediateDirectories: true)
    try Data().write(to: folder.appendingPathComponent("artifacts/notvm-efi.fd"))
    setenv("NOTVM_LIBRARY", kept.path, 1)
    setenv("NOTVM_ROOT", folder.path, 1)
    let library = Library()
    unsetenv("NOTVM_ROOT")
    let tool = folder.appendingPathComponent("notvm")
    try Data(standIn(keeping: folder, engine: lab == nil ? nil : Lab.environment["NOTVM_SETUP_ENGINE"],
                     firmware: Lab.environment["NOTVM_SETUP_FIRMWARE"]).utf8).write(to: tool)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    library.binaryOverride = tool
    library.downloads.notices = Notices.shared
    library.downloads.showInDock = { _ in }

    // The image is one already here, as a kept download is.
    let installer = try #require(Installer.all.first)
    let image = library.installers.appendingPathComponent("debian.iso")
    try FileManager.default.createDirectory(at: library.installers, withIntermediateDirectories: true)
    try? FileManager.default.removeItem(at: image)
    if lab == nil {
        // What `Unattended.parts` reads of an installer's image.
        let tree = folder.appendingPathComponent("tree")
        for (path, words) in [(".disk/id/ab12-cd", ""), ("EFI/boot/bootaa64.efi", "shim"),
                              ("EFI/boot/grubaa64.efi", "grub")] {
            let file = tree.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(words.utf8).write(to: file)
        }
        let pack = try Process.run(URL(fileURLWithPath: "/usr/bin/bsdtar"), arguments: [
            "-cf", image.path, "--format=iso9660", "--options=rockridge", "-C", tree.path, ".disk", "EFI",
        ])
        pack.waitUntilExit()
    } else {
        try FileManager.default.copyItem(at: URL(fileURLWithPath: Lab.environment["NOTVM_SETUP_IMAGE"]!), to: image)
    }
    let hash = try Installer.sha256(of: image)
    let bytes = try #require(try FileManager.default.attributesOfItem(atPath: image.path)[.size] as? Int64)
    library.downloads.lookUp = { _ in
        Downloads.Offer(file: "debian.iso", url: URL(string: "https://example.invalid/debian.iso")!,
                        checksum: .sha256(hash), bytes: bytes, kept: true)
    }
    library.downloads.find(installer, into: library)
    try await until("the offer") { if case .offered = library.downloads.states[installer.id] { true } else { false } }

    library.asked = .account(name: "Lab Person", user: "labperson", password: password, again: password)
    let window = FrontWindow(InstallersView().environment(library), width: 700, height: 800)
    defer { window.dismiss() }
    try await until("the sheet") { window.attachedSheet?.element("Install")?.enabled == true }
    let sheet = try #require(window.attachedSheet)
    try await sheet.press("Install") { window.attachedSheet == nil }

    try await until("the machine to start") { FileManager.default.fileExists(atPath: folder.appendingPathComponent("drive.1").path) }
    let argv = try String(contentsOf: folder.appendingPathComponent("argv.1"), encoding: .utf8)
        .split(separator: "\n").map(String.init)
    let machine = try #require(library.machines.first)
    let drive = Unattended.drive(of: machine.id, in: library.folder)
    // The answers' drive before the installer, so that its boot loader is found first.
    let sticks = argv.indices.filter { argv[$0] == "--usb-image" }.map { argv[$0 + 1] }
    #expect(sticks == [drive.path, image.path])
    #expect(argv.contains(machine.disk))
    #expect(!argv.contains { $0.contains(password) })

    let used = try Data(contentsOf: folder.appendingPathComponent("drive.1"))
    #expect(used.range(of: Data("d-i passwd/username string labperson\n".utf8)) != nil)
    #expect(used.range(of: Data("d-i passwd/user-fullname string Lab Person\n".utf8)) != nil)
    #expect(used.range(of: Data("passwd/user-password-crypted password $6$".utf8)) != nil)
    #expect(used.range(of: Data(password.utf8)) == nil)
    let mode = try FileManager.default.attributesOfItem(atPath: folder.appendingPathComponent("drive.1").path)
    #expect(mode[.posixPermissions] as? Int == 0o600)
    // Nothing the app has written holds the password, in any of its files (the image apart, which it only reads).
    func holding() -> [String] {
        (FileManager.default.enumerator(atPath: kept.path)?.allObjects as? [String] ?? [])
            .filter { !$0.hasSuffix(".iso") && !$0.hasSuffix(".img") }
            .filter { (try? Data(contentsOf: kept.appendingPathComponent($0)))?.range(of: Data(password.utf8)) != nil }
    }
    #expect(holding() == [])

    guard lab != nil else {
        // The stand-in ends at once: the run is over, and its drive is gone.
        try await until("the drive to be deleted") { !FileManager.default.fileExists(atPath: drive.path) }
        return
    }
    // From here nothing is touched: the app's own code ends the installation and starts the installed system.
    let started = ContinuousClock.now
    func say(_ words: String) {
        let line = "\(Int((ContinuousClock.now - started).components.seconds))s \(words)\n"
        let log = folder.appendingPathComponent("test.log")
        let old = (try? Data(contentsOf: log)) ?? Data()
        try? (old + Data(line.utf8)).write(to: log)
    }
    say("installer started, disk \(machine.disk)")
    while FileManager.default.fileExists(atPath: drive.path) || library.running.isEmpty {
        if !FileManager.default.fileExists(atPath: drive.path), library.running.isEmpty { break }
        try await Task.sleep(for: .seconds(5))
    }
    try await Task.sleep(for: .seconds(5))
    let installed = library.machines.first?.installer == nil
    say("installer ended: installed=\(installed) running=\(!library.running.isEmpty)")
    for notice in Notices.shared.items { say("notice: \(notice.text)") }
    if let problem = library.problem { say("problem: \(problem)") }
    #expect(holding() == [])
    try Data().write(to: folder.appendingPathComponent(installed ? "installed" : "failed"))
    while !FileManager.default.fileExists(atPath: folder.appendingPathComponent("done").path) {
        try await Task.sleep(for: .seconds(2))
    }
    if let id = library.machines.first?.id, library.running.contains(id) { library.forceStop(id) }
    try await until("the machine to stop") { library.running.isEmpty }
}
