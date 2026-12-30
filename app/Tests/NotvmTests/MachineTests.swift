import Foundation
import SwiftUI
import Testing
import os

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

@Test func everySystemIsGivenTheSharedFolderOverTheNetwork() {
    var machine = Machine(name: "w", system: .windows, disk: "w.img")
    machine.share = "/tmp/folder"
    #expect(arguments(machine).contains("--web-share-ro"))
    #expect(!arguments(machine).contains("--share-ro"))
    machine.system = .linux
    #expect(arguments(machine).contains("--web-share-ro"))
    #expect(arguments(machine).contains("--share-ro"))
    machine.shareWritable = true
    #expect(arguments(machine).contains("--web-share"))
    #expect(arguments(machine).contains("--share"))
    // Hidden, only the way that says nothing about being virtual.
    machine.stealth = true
    #expect(arguments(machine).contains("--web-share"))
    #expect(!arguments(machine).contains("--share"))
    machine.offline = true
    #expect(!arguments(machine).contains("--web-share"))
}

@Test func theHelperIsServedOnlyWhenAskedForAndOnlyWithANetwork() {
    var machine = Machine(name: "l", system: .linux, disk: "l.img")
    #expect(!arguments(machine).contains("--helper"))
    machine.helper = true
    #expect(arguments(machine).contains("--helper"))
    #expect(!arguments(machine).contains("--printing"))
    machine.printing = true
    #expect(arguments(machine).contains("--printing"))
    // Saved, not opened, unless the person asked for Preview; and never without printing itself.
    #expect(!arguments(machine).contains("--print-open"))
    machine.printingOpens = true
    #expect(arguments(machine).contains("--print-open"))
    machine.printing = nil
    #expect(!arguments(machine).contains("--print-open"))
    machine.printing = true
    machine.printingOpens = nil
    machine.offline = true
    #expect(!arguments(machine).contains("--helper"))
}

@Test func theSystemIsGuessedFromAnImagesName() {
    for name in ["Win11_25H2_Arm64.iso", "windows-10", "win10 pro", "Windows11_Client_arm64_en-gb"] {
        #expect(Machine.System.guess(from: name) == .windows, "\(name)")
    }
    for name in ["debian-13-netinst", "darwin-test", "twin-peaks-linux", "Fedora-Workstation"] {
        #expect(Machine.System.guess(from: name) == .linux, "\(name)")
    }
    #expect(Machine.System.guess(from: "FreeBSD-15.0-arm64") == .custom)
    #expect(Machine.System.guess(from: "miniroot80.img") == .custom)
    #expect(Machine.System.guess(from: "install80.iso") == .custom)
}

/// OpenBSD's installer is not seen on a machine with the graphics adapter.
@MainActor @Test func anOpenBSDMachineIsMadeWithoutTheGraphicsAdapter() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    // A library of its own, so that nothing of the user's is read or started.
    setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
    let library = Library()
    func graphics(with image: String) throws -> Bool {
        let installer = folder.appendingPathComponent(image)
        let id = try #require(library.create(name: image, system: .custom, gigabytes: 1, installer: installer))
        return try #require(library.machines.first { $0.id == id }).graphics
    }
    #expect(try !graphics(with: "miniroot80.img"))
    #expect(try graphics(with: "FreeBSD-15.2-RELEASE-arm64-aarch64-bootonly.iso"))
}

@Test func theBSDInstallersAreFoundAndHeldToTheirChecksums() throws {
    let free = try #require(Installer.all.first { $0.name.hasPrefix("FreeBSD") })
    let open = try #require(Installer.all.first { $0.name.hasPrefix("OpenBSD") })
    let iso = "FreeBSD-15.2-RELEASE-arm64-aarch64-bootonly.iso"
    let listing = """
        <a href="\(iso).xz">x</a> <a href="\(iso)">x</a> <a href="FreeBSD-15.2-RC2-arm64-aarch64-bootonly.iso">x</a>
        <a href="CHECKSUM.SHA256-FreeBSD-15.2-RELEASE-arm64-aarch64">x</a>
        <a href="CHECKSUM.SHA256-FreeBSD-15.2-RELEASE-arm64-aarch64-RPI">x</a>
        """
    #expect(Installer.newest(in: listing, matching: free.pattern) == iso)
    guard case .sha256(let sums) = free.sums else { throw CocoaError(.fileNoSuchFile) }
    #expect(Installer.newest(in: listing, matching: sums) == "CHECKSUM.SHA256-FreeBSD-15.2-RELEASE-arm64-aarch64")
    let files = #"<a href="SHA256">x</a> <a href="SHA256.sig">x</a> <a href="miniroot80.img">x</a>"#
    #expect(Installer.newest(in: files, matching: open.pattern) == "miniroot80.img")
    let hash = String(repeating: "a", count: 64)
    #expect(Installer.checksum(of: "miniroot80.img", in: "SHA256 (miniroot80.img) = \(hash)\n") == hash)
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

    machine.hardware = Machine.Hardware()
    #expect(!arguments(machine).contains("--nic"))
    machine.identity = Identity(model: "Surface Laptop 7")
    #expect(arguments(machine).firstIndex(of: "--nic").map { arguments(machine)[$0 + 1] } == "intel")
}

@Test func theMicrophoneAndCameraAreOffUnlessAskedFor() {
    var machine = Machine(name: "m", system: .linux, disk: "d")
    #expect(!machine.arguments(firmware: "f", capture: "c").contains("--microphone"))
    #expect(!machine.arguments(firmware: "f", capture: "c").contains("--camera"))
    machine.microphone = true
    machine.camera = true
    #expect(machine.arguments(firmware: "f", capture: "c").contains("--microphone"))
    #expect(machine.arguments(firmware: "f", capture: "c").contains("--camera"))
    // Without a sound card there is nowhere for the microphone to be, and without USB nowhere for the camera.
    machine.system = .custom
    machine.hardware.usb = false
    machine.sound = false
    #expect(!machine.arguments(firmware: "f", capture: "c").contains("--microphone"))
    #expect(!machine.arguments(firmware: "f", capture: "c").contains("--camera"))
}

@Test func limitsAndOfflineReachTheCommandLine() {
    var machine = Machine(name: "m", system: .linux, disk: "d")
    #expect(!arguments(machine).contains("--net-down"))
    machine.downloadLimit = 10
    machine.uploadLimit = 5
    machine.offline = true
    machine.background = true
    let args = arguments(machine)
    #expect(args.firstIndex(of: "--net-down").map { args[$0 + 1] } == "10")
    #expect(args.firstIndex(of: "--net-up").map { args[$0 + 1] } == "5")
    #expect(args.filter { $0 == "--no-net" }.count == 1)
    #expect(args.contains("--background"))
}

@Test func theCoresAndTheBatterySaverReachTheCommandLine() throws {
    var machine = Machine(name: "m", system: .linux, disk: "d")
    #expect(!arguments(machine).contains("--cores"))
    #expect(!arguments(machine).contains("--battery-saver"))
    machine.cores = .any
    #expect(!arguments(machine).contains("--cores"))
    machine.cores = .efficiency
    var args = arguments(machine)
    #expect(args.firstIndex(of: "--cores").map { args[$0 + 1] } == "efficiency")
    machine.cores = .performance
    machine.batterySaver = true
    args = arguments(machine)
    #expect(args.firstIndex(of: "--cores").map { args[$0 + 1] } == "performance")
    #expect(args.contains("--battery-saver"))
    // A list saved before these settings existed still reads.
    let old = try JSONDecoder().decode(Machine.self, from: Data(#"{"id":"\#(UUID().uuidString)","name":"o","system":"Linux","disk":"o.img","cpus":2,"memoryGB":4,"width":1920,"height":1200,"sound":true,"graphics":true,"acceleration":false}"#.utf8))
    #expect(old.cores == nil && old.batterySaver == nil)
}

@Test func aMachinesProcessIsConfinedUnlessItsDeveloperSettingsSayOtherwise() {
    var machine = Machine(name: "l", system: .linux, disk: "l.img")
    machine.acceleration = true
    #expect(arguments(machine).contains("--sandbox") && !arguments(machine).contains("--no-sandbox"))
    // What has not been tried inside it is left to `notvm`, which leaves it out and says so.
    machine.microphone = true
    #expect(!arguments(machine).contains("--sandbox"))
    machine.microphone = nil
    machine.camera = true
    #expect(!arguments(machine).contains("--sandbox"))
    machine.camera = nil
    machine.vulkan = true
    #expect(!arguments(machine).contains("--sandbox"))
    machine.vulkan = nil
    #expect(arguments(machine).contains("--sandbox"))
    // The way out for a machine that the profile stops from working.
    machine.advanced.sandbox = false
    #expect(arguments(machine).contains("--no-sandbox") && !arguments(machine).contains("--sandbox"))
    // Windows has no 3D and no Vulkan, and Mac machines are Apple's own to confine.
    machine.system = .windows
    machine.advanced.sandbox = nil
    #expect(arguments(machine).contains("--sandbox"))
    #expect(!arguments(Machine(name: "m", system: .macos, disk: "m.img")).contains("--sandbox"))
    // A machine from an archive starts confined whatever the archive says.
    var hostile = Machine(name: "h", system: .linux, disk: "h.img")
    hostile.advanced.sandbox = false
    #expect(!arguments(hostile.imported()).contains("--no-sandbox"))
    // A list saved before the setting existed still reads.
    let old = try? JSONDecoder().decode(Machine.self, from: Data(#"{"id":"\#(UUID().uuidString)","name":"o","system":"Linux","disk":"o.img","cpus":2,"memoryGB":4,"width":1920,"height":1200,"sound":true,"graphics":true,"acceleration":false}"#.utf8))
    #expect(old?.advanced.sandbox == nil)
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
    // A touchpad takes the place of the captured mouse, and is not given unless asked for.
    machine.touchpad = true
    args = arguments(machine)
    #expect(args.filter { $0 == "--pointer" }.count == 1)
    #expect(args.firstIndex(of: "--pointer").map { args[$0 + 1] } == "touchpad")
    machine.touchpad = false
    machine.captureMouse = false
    #expect(!arguments(machine).contains("--pointer"))
}

@Test func theSetupScreenIsOnUnlessTurnedOff() {
    var machine = Machine(name: "l", system: .linux, disk: "l.img")
    #expect(!arguments(machine).contains("--no-setup-screen"))
    machine.setupScreen = false
    #expect(arguments(machine).contains("--no-setup-screen"))
    machine.setupScreen = nil
    #expect(!arguments(machine).contains("--no-setup-screen"))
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

@Test func theMemoryIsWhatTheMachineSaysItTakes() throws {
    #expect(Control.memory(in: "memory 2003828736 twice=1710227456") == 2_003_828_736)
    #expect(Control.memory(in: "memory 5") == 5)
    for answer in ["unknown request", "this Mac does not say", "", "memory", "memory x", "memory -1", "memory \(UInt64.max)"] {
        #expect(Control.memory(in: answer) == nil)
    }
    var meter = Meter()
    let said = meter.read(getpid(), taken: 5)
    #expect(said?.memory == 5)
    // One that does not say, as an engine from before.
    let counted = meter.read(getpid(), taken: nil)
    #expect(try #require(counted).memory > 1 << 20)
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
    let trashed = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: trashed, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: trashed) }
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("drop-\(getpid())")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.moveToTrash = { try FileManager.default.moveItem(at: $0, to: trashed.appendingPathComponent($0.lastPathComponent)) }
    let iso = dir.appendingPathComponent("Windows11.iso")
    let img = dir.appendingPathComponent("old.img")
    let note = dir.appendingPathComponent("notes.txt")
    for file in [iso, img, note] { try Data(count: 4).write(to: file) }
    #expect(library.accept([note]) == false)
    #expect(library.accept([dir]) == false)
    // An installer image alone is asked about first.
    #expect(library.accept([iso]))
    #expect(library.trying == iso && library.machines.isEmpty)
    #expect(library.keep(installer: iso) != nil)
    #expect(library.machines.last?.system == .windows)
    #expect(library.machines.last?.installer == iso.path)
    let made = try #require(library.machines.last)
    #expect(library.owns(made))
    #expect(library.add(disk: img) != nil)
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

@Test @MainActor func aThrowawayMachineIsDeletedWhenItPowersOffAndTheImageIsLeftAlone() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.moveToTrash = { try FileManager.default.removeItem(at: $0) }
    var started: [Machine] = []
    library.launch = {
        started.append($1)
        return true
    }
    for name in ["live.iso", "stick.img"] {
        let image = dir.appendingPathComponent(name)
        try Data(count: 4096).write(to: image)
        let made = await library.tryOut(image)
        let id = try #require(made)
        let machine = try #require(library.machines.first { $0.id == id })
        #expect(started.last?.id == id && started.last?.isThrowaway == true)
        #expect(arguments(machine).contains("--disposable"))
        let drive = try #require(machine.installer)
        // A CD is attached where it is; a disk the machine could write to is a copy.
        #expect((drive == image.path) == name.hasSuffix("iso"))
        #expect(FileManager.default.fileExists(atPath: drive))
        try Data(count: 1).write(to: URL(fileURLWithPath: machine.disk + ".nvram"))

        library.ended(id, status: 0)
        #expect(library.machines.isEmpty && library.problem == nil)
        #expect(!FileManager.default.fileExists(atPath: machine.disk))
        #expect(!FileManager.default.fileExists(atPath: machine.disk + ".nvram"))
        #expect(FileManager.default.fileExists(atPath: drive) == name.hasSuffix("iso"))
        #expect(FileManager.default.fileExists(atPath: image.path))
    }
}

@Test @MainActor func aThrowawayThatDoesNotStartOrIsFoundToBeOffIsDeletedAndAKeptOneIsNot() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    let image = dir.appendingPathComponent("live.iso")
    try Data(count: 4).write(to: image)

    library.moveToTrash = { try FileManager.default.removeItem(at: $0) }
    library.launch = { _, _ in false }
    let refused = await library.tryOut(image)
    #expect(refused == nil && library.machines.isEmpty)

    library.launch = { _, _ in true }
    let made = await library.tryOut(image)
    let id = try #require(made)
    // Still running, then not answering for a short while, as during a restart.
    library.sweepThrowaways(alive: [id])
    for _ in 0..<9 { library.sweepThrowaways(alive: []) }
    #expect(library.machines.count == 1)
    library.sweepThrowaways(alive: [])
    #expect(library.machines.isEmpty)

    // Told not to throw changes away, it stays.
    let second = await library.tryOut(image)
    var kept = try #require(library.machines.first { $0.id == second })
    kept.disposable = false
    library.update(kept)
    library.ended(kept.id, status: 0)
    for _ in 0..<20 { library.sweepThrowaways(alive: []) }
    #expect(library.machines.map(\.id) == [kept.id])
    #expect(FileManager.default.fileExists(atPath: kept.disk))
}

@Test func theNewestInstallerIsPickedFromAListing() {
    let listing = #"<a href="ubuntu-24.04.3-live-server-arm64.iso">x</a> <a href="ubuntu-24.04.10-live-server-arm64.iso">y</a> <a href="ubuntu-24.04.5-live-server-arm64+largemem.iso">z</a> <a href="ubuntu-24.04.9-desktop-arm64.iso">d</a>"#
    #expect(Installer.newest(in: listing, matching: #"ubuntu-[0-9.]+-live-server-arm64\.iso"#) == "ubuntu-24.04.10-live-server-arm64.iso")
    #expect(Installer.newest(in: listing, matching: #"nothing"#) == nil)
}

@Test func aChecksumIsFoundByFileName() {
    let hash = String(repeating: "ab", count: 32)
    let sums = "\(hash)  debian-13-arm64-netinst.iso\n\(String(repeating: "cd", count: 32)) *other.iso\n"
    #expect(Installer.checksum(of: "debian-13-arm64-netinst.iso", in: sums) == hash)
    #expect(Installer.checksum(of: "other.iso", in: sums) == String(repeating: "cd", count: 32))
    #expect(Installer.checksum(of: "missing.iso", in: sums) == nil)
    #expect(Installer.checksum(of: "f.iso", in: "# f.iso: 3 bytes\nSHA256 (f.iso) = \(hash)\n") == hash)
}

@Test func aFilesChecksumIsComputed() throws {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("sha-\(getpid())")
    try Data("abc".utf8).write(to: file)
    defer { try? FileManager.default.removeItem(at: file) }
    #expect(try Installer.sha256(of: file) == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
}

/// A machine that has hung takes no request either, which a long one waits for once the socket is full.
@Test(.timeLimit(.minutes(1))) func aLongRequestToAMachineThatReadsNothingIsGivenUp() async throws {
    let disk = FileManager.default.temporaryDirectory.appendingPathComponent("hung-\(UUID().uuidString).img")
    try Data().write(to: disk)
    defer { try? FileManager.default.removeItem(at: disk) }
    let real = try #require(realpath(disk.path, nil))
    defer { free(real) }
    let folder = "/tmp/notvm-\(getuid())"
    mkdir(folder, 0o700)
    let path = folder + "/" + Control.socketName(String(cString: real))
    var address = sockaddr_un()
    address.sun_family = sa_family_t(AF_UNIX)
    withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: Array(path.utf8)) }
    let listener = socket(AF_UNIX, SOCK_STREAM, 0)
    defer {
        close(listener)
        unlink(path)
    }
    let bound = withUnsafePointer(to: &address) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
            bind(listener, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
        }
    }
    try #require(bound == 0 && listen(listener, 1) == 0)
    let answered = OSAllocatedUnfairLock(initialState: false)
    Thread.detachNewThread {
        _ = Control.ask(disk.path, "type " + String(repeating: "a", count: 60_000), within: 200)
        answered.withLock { $0 = true }
    }
    for _ in 0..<50 where !answered.withLock({ $0 }) { try await Task.sleep(for: .milliseconds(100)) }
    #expect(answered.withLock { $0 }, "still waiting")
}

@Test func linksNameAVerbAndAMachine() {
    #expect(MachineLink(URL(string: "notvm://start/Debian")!) == MachineLink(URL(string: "notvm://start/Debian")!))
    #expect(MachineLink(URL(string: "notvm://pause/My%20Mac")!)?.machine == "My Mac")
    // A name is written in the address once, as `notvm run` writes it, and read back once.
    #expect(MachineLink(URL(string: "notvm://start/50%25%20off")!)?.machine == "50% off")
    #expect(MachineLink(URL(string: "notvm://start/100%2525")!)?.machine == "100%25")
    #expect(MachineLink(URL(string: "notvm://start/Work%2FHome")!)?.machine == "Work/Home")
    #expect(MachineLink(URL(string: "notvm://stop/Debian")!)?.verb == .stop)
    #expect(MachineLink(URL(string: "notvm://resume/Debian")!)?.verb == .resume)
    #expect(MachineLink(URL(string: "notvm://screenshot/Debian")!)?.verb == .screenshot)
    #expect(MachineLink(URL(string: "notvm://format/Debian")!) == nil)
    #expect(MachineLink(URL(string: "notvm://start")!) == nil)
    #expect(MachineLink(URL(string: "https://start/Debian")!) == nil)
}

@Test func immersiveModeIsOnlyAskedForWhenChosen() {
    var machine = Machine(name: "m", system: .linux, disk: "d")
    #expect(!arguments(machine).contains("--immersive"))
    machine.immersive = true
    #expect(arguments(machine).contains("--immersive"))
}

@Test func onlyChangedShortcutsAndAChosenDisplayArePassedOn() {
    #expect(ImmersiveChoices(display: "", shortcuts: ["pause": "ctrl+option+p"]).options.isEmpty)
    let changed = ImmersiveChoices(display: "Studio Display", fillNotch: true, shortcuts: ["pause": "ctrl+cmd+f5"])
    #expect(
        changed.options
            == ["--immersive-display", "Studio Display", "--shortcuts", "pause=ctrl+cmd+f5", "--fill-notch"])
}

@Test func eachMachineHasItsOwnImmersiveChoices() throws {
    let defaults = MemoryDefaults()
    defaults.set(true, forKey: Immersion.fillNotch)
    defaults.set("ctrl+cmd+f5", forKey: Shortcut.Purpose.pause.setting)
    // What an earlier version saved for the whole app holds until a machine is given its own.
    var machine = Machine(name: "l", system: .linux, disk: "d")
    #expect(machine.immersiveChoices(defaults).options == ["--shortcuts", "pause=ctrl+cmd+f5", "--fill-notch"])
    machine.immersion = ImmersiveChoices(fillNotch: false)
    #expect(machine.immersiveChoices(defaults).options.isEmpty)
    // And they are saved with the machine.
    let saved = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(machine))
    #expect(saved.immersion == machine.immersion)
}

@Test func aShortcutTakesTwoModifiers() {
    #expect(Shortcut(keyCode: 35, flags: [.control]) == nil)
    #expect(Shortcut(keyCode: 35, flags: [.control, .shift]) == nil)
    #expect(Shortcut(keyCode: 35, flags: [.control, .option])?.text == "ctrl+option+p")
    #expect(Shortcut(text: "ctrl+option+return").label == "⌃⌥↩")
}

@Test @MainActor func aDamagedListIsSetAsideAndNeverWrittenOver() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let list = dir.appendingPathComponent("machines.json")
    try Data("[{half a list".utf8).write(to: list)
    setenv("NOTVM_LIBRARY", dir.path, 1)

    let library = Library()
    #expect(library.machines.isEmpty)
    #expect(library.problem != nil)
    library.add(disk: dir.appendingPathComponent("new.img"))

    let kept = try FileManager.default.contentsOfDirectory(atPath: dir.path)
        .first { $0.hasPrefix("machines-unreadable-") }
    #expect(try String(contentsOf: dir.appendingPathComponent(try #require(kept)), encoding: .utf8) == "[{half a list")
    #expect(try JSONDecoder().decode([Machine].self, from: Data(contentsOf: list)).count == 1)
}

@Test @MainActor func onlyRawDisksAreAttachedAndOnlyOnce() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()

    let packed = dir.appendingPathComponent("packed.img")
    try Data([0x51, 0x46, 0x49, 0xfb, 0, 0, 0, 3]).write(to: packed)
    #expect(library.add(disk: packed) == nil)
    #expect(library.add(disk: dir.appendingPathComponent("letter.txt")) == nil)
    #expect(library.problem != nil)

    let disk = dir.appendingPathComponent("disk.img")
    try Data(count: 512).write(to: disk)
    let first = try #require(library.add(disk: disk))
    #expect(library.add(disk: disk) == first)
    #expect(library.machines.filter { $0.disk == disk.path }.count == 1)
}

@Test func otherProgramsDisksAreToldFromRawOnes() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    func file(_ name: String, _ bytes: Data) throws -> URL {
        let url = dir.appendingPathComponent(name)
        try bytes.write(to: url)
        return url
    }
    let qcow = Data([0x51, 0x46, 0x49, 0xfb, 0, 0, 0, 3])
    // By name, or by what a file called a raw disk holds.
    #expect(Library.isForeign(dir.appendingPathComponent("a.QCOW2")))
    #expect(Library.isForeign(dir.appendingPathComponent("a.vmdk")))
    #expect(Library.isForeign(try file("cloud.img", qcow)))
    #expect(Library.isForeign(try file("cloud.raw", Data("KDMV".utf8))))
    #expect(!Library.isForeign(try file("disk.img", Data(count: 512))))
    #expect(!Library.isForeign(try file("work.ndisk", qcow)))
    var vdi = Data("<<< Oracle VM VirtualBox Disk Image >>>\n".utf8)
    vdi.append(Data(count: 64 - vdi.count))
    vdi.append(Data([0x7f, 0x10, 0xda, 0xbe]))
    for name in ["old.vhd", "new.VHDX", "box.vdi"] {
        #expect(Library.isForeign(dir.appendingPathComponent(name)), "\(name)")
    }
    for (name, bytes) in [("a.img", vdi), ("b.raw", Data("vhdxfile".utf8)), ("c.img", Data("conectix".utf8))] {
        let file = try file(name, bytes)
        #expect(Library.isForeign(file) && Library.isPacked(file), "\(name)")
    }
}

@Test func whyAnImageCouldNotBeCopiedIsSaidWithItsName() {
    let image = URL(fileURLWithPath: "/x/old.vhd")
    #expect(Library.importFailure("/x/old.vhd: the image is damaged.", image)
        == "Could not copy “old.vhd”. The image is damaged.")
    #expect(Library.importFailure("/x/old.vhd: there is not enough room for the disk.", image)
        == "Could not copy “old.vhd”: there is not enough free space for it on this Mac.")
    #expect(Library.importFailure("No space left on device (os error 28)", image).contains("free space"))
    #expect(Library.importFailure("Part of notvm is missing.", image).hasSuffix("Part of notvm is missing."))
}

@Test @MainActor func anotherProgramsDiskIsNotMadeASecondDisk() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    var machine = Machine(name: "m", system: .linux, disk: "")
    let descriptor = Data("# Disk DescriptorFile\nversion=1\n".utf8)
    for (name, bytes) in [("a.img", Data([0x51, 0x46, 0x49, 0xfb])), ("b.vmdk", Data("KDMV".utf8)),
                          ("c.img", descriptor), ("d.qcow2", Data(count: 4))] {
        let file = dir.appendingPathComponent(name)
        try bytes.write(to: file)
        library.problem = nil
        library.secondDisk(file, for: &machine)
        #expect(machine.secondDisk == nil, "\(name)")
        #expect(library.problem?.contains("notvm img import") == true)
    }
    let raw = dir.appendingPathComponent("data.img")
    try Data(count: 512).write(to: raw)
    library.secondDisk(raw, for: &machine)
    #expect(machine.secondDisk == raw.path)
}

@Test @MainActor func theReasonForAStopIsTakenFromTheConsole() {
    let console = "boot\r\nnotvm: cannot resume from x: the disk has changed since. --discard-state starts the machine afresh\r\nbye\n"
    let why = Library.reason(in: console)
    #expect(why?.hasPrefix("Cannot resume") == true)
    #expect(why?.hasSuffix(".") == true)
    #expect(why?.contains("Discard Saved State") == true)
    #expect(Library.reason(in: "nothing of ours") == nil)
    // One that a newer notvm suspended is to be resumed there, and what discarding it costs is said.
    let newer = Library.reason(in: """
        notvm: cannot resume from x: another version of notvm wrote it. Resume the machine in that version, which is \
        probably a newer one. --discard-state starts it afresh and loses what was not saved
        """)
    #expect(newer?.contains("Resume the machine in that version") == true)
    #expect(newer?.hasSuffix("Discard Saved State on the machine’s page starts it afresh, and what was not saved is lost.") == true)
    #expect(newer?.contains("--") == false)
}

@Test func theMenuShowsTheChosenShortcut() {
    let chosen = Shortcut(text: "ctrl+cmd+f").menuEquivalent
    #expect(chosen?.key == "f")
    #expect(chosen?.modifiers == [.control, .command])
    #expect(Shortcut(text: "ctrl+option+return").menuEquivalent?.key == .return)
    #expect(Shortcut(text: "ctrl+option+f5").menuEquivalent == nil)
}

@Test func thePageShownIsKeptAndReadBack() {
    let pages: [Page] = [.overview, .installers, .machine(UUID())]
    #expect(pages.allSatisfy { Page(stored: $0.stored) == $0 })
    #expect(Page(stored: "no such page") == nil)
    // Wi-Fi and Bluetooth were pages once; a launch that finds one kept has no page to go back to.
    #expect(Page(stored: "wifi") == nil)
    #expect(Page(stored: "bluetooth") == nil)
}

/// A watched setting with a dot in its name has the app redraw without end.
@Test func noSettingHasADotInItsName() {
    let names = [Settings.menuBar, Settings.keepAwake, Settings.page, Settings.onboarded, Settings.notify,
                 Immersion.display] + Shortcut.Purpose.allCases.map(\.setting)
    #expect(names.allSatisfy { !$0.contains(".") })
}

@Test func aHiddenMachineHasNothingThatSaysItIsVirtual() {
    var machine = Machine(name: "l", system: .linux, disk: "l.img")
    (machine.share, machine.returnMemory, machine.stealth) = ("/tmp/shared", true, true)
    let args = arguments(machine)
    #expect(args.contains("--stealth"))
    #expect(!args.contains("--gpu") && !args.contains("--share-ro") && !args.contains("--balloon"))
    machine.system = .windows
    #expect(arguments(machine).contains("--stealth"))
    #expect(!arguments(machine).contains("--share-ro") && !arguments(machine).contains("--balloon"))
}

@Test func aHiddenMachineKeepsTheGraphicsAdapterOnlyForAcceleration() {
    var machine = Machine(name: "l", system: .linux, disk: "l.img")
    machine.stealth = true
    #expect(!arguments(machine).contains("--gpu"))
    machine.acceleration = true
    let args = arguments(machine)
    #expect(args.contains("--stealth") && args.contains("--gpu"))
    // Still nothing else that says it is virtual.
    machine.share = "/tmp/shared"
    machine.returnMemory = true
    #expect(!arguments(machine).contains("--share-ro") && !arguments(machine).contains("--balloon"))
    machine.graphics = false
    #expect(!arguments(machine).contains("--gpu"))
}

@Test func onlyWindowsIsGivenAClockOfLocalTime() {
    #expect(arguments(Machine(name: "w", system: .windows, disk: "d")).contains("--local-clock"))
    #expect(!arguments(Machine(name: "l", system: .linux, disk: "d")).contains("--local-clock"))
}

@Test func aMachineCanStartAtADateWithTimeServersBlocked() {
    var machine = Machine(name: "l", system: .linux, disk: "d")
    #expect(!arguments(machine).contains("--clock"))
    machine.advanced.startDate = Date(timeIntervalSince1970: 1_551_432_600)
    var args = arguments(machine)
    let at = args.firstIndex(of: "--clock")
    #expect(at.map { args[$0 + 1] } == "2019-03-01T09:30:00Z")
    #expect(args.contains("--block-ntp") && !args.contains("--clock-run"))
    machine.advanced.clockFrozen = true
    machine.advanced.blockTimeServers = false
    args = arguments(machine)
    #expect(args.contains("--clock-run") && args.contains("frozen") && !args.contains("--block-ntp"))
    // A machine with no network has nothing to block.
    machine.advanced.blockTimeServers = nil
    machine.offline = true
    #expect(!arguments(machine).contains("--block-ntp"))
    // A list saved before there were dates still reads, with none.
    let old = try! JSONDecoder().decode(Machine.Developer.self, from: Data(#"{"forward":"","capture":false,"timings":false,"mac":"","usbDevice":"","options":""}"#.utf8))
    #expect(old.startDate == nil && old.clock == nil)
}

@Test func usbDevicesAreReadFromTheList() {
    let found = USBDevice.list(from: "1050:0407  Full speed Yubico YubiKey\n0bda:8179  High speed \nno USB devices are plugged in\n")
    #expect(found.map(\.id) == ["1050:0407", "0bda:8179"])
    #expect(found.map(\.name) == ["Yubico YubiKey", "0bda:8179"])
}

@Test func aMacIsStartedWithItsOwnProgramsOptions() {
    var machine = Machine(name: "m", system: .macos, disk: "m.img")
    machine.installer = "UniversalMac_26.ipsw"
    machine.share = "/tmp/folder"
    let args = arguments(machine)
    #expect(args.prefix(2) == ["run", "m.img"])
    #expect(args.firstIndex(of: "--install").map { args[$0 + 1] } == "UniversalMac_26.ipsw")
    #expect(args.contains("--share-ro"))
    #expect(!args.contains("--firmware"))
    #expect(!machine.hidden && !machine.hasUSB)
    #expect(Machine.System.guess(from: "UniversalMac_26.6.2_25G83_Restore.ipsw") == .macos)
}

@Test func theRestoreImagesAddressIsReadFromWhatTheProgramPrints() {
    let url = Installer.restoreImage(in: "26.6.2 https://updates.cdn-apple.com/a/UniversalMac_Restore.ipsw\n")
    #expect(url?.lastPathComponent == "UniversalMac_Restore.ipsw")
    #expect(Installer.restoreImage(in: "notvm: This Mac cannot run that version of macOS.\n") == nil)
}

@Test func onlyNotvmsOwnMachinesCanBeWorkedFromTheApp() {
    // notvm-mac opens no control socket, so nothing that goes through one is offered for a macOS machine.
    #expect(Machine(name: "m", system: .macos, disk: "d").hasControls == false)
    for system in [Machine.System.linux, .windows, .custom] {
        #expect(Machine(name: "n", system: system, disk: "d").hasControls)
    }
}

@Test func aHiddenWindowsIsGivenNoUSBScreen() {
    var machine = Machine(name: "w", system: .windows, disk: "d")
    #expect(!arguments(machine).contains("--stealth"))
    machine.stealth = true
    #expect(arguments(machine).contains("--stealth"))
    #expect(arguments(machine).contains("--no-usb-display"))
    machine.system = .linux
    #expect(!arguments(machine).contains("--no-usb-display"))
}

@Test func aSecondDiskIsLeftOutWhileChangesAreThrownAway() {
    var machine = Machine(name: "l", system: .linux, disk: "d.img")
    machine.secondDisk = "data.ndisk"
    #expect(arguments(machine).firstIndex(of: "--second-disk").map { arguments(machine)[$0 + 1] } == "data.ndisk")
    machine.disposable = true
    #expect(!arguments(machine).contains("--second-disk"))
}

@MainActor @Test func aTemplateIsNotStarted() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("template-\(getpid())")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    // A library of its own, so that nothing of the user's is read or started.
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    var machine = Machine(name: "t", system: .linux, disk: "/dev/null")
    machine.template = true
    library.start(machine)
    #expect(library.problem?.contains("template") == true)
    #expect(!library.running.contains(machine.id))
}

@MainActor @Test func anExportedMachineOpensAsANewOne() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("export-\(getpid())")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    let disk = dir.appendingPathComponent("arch.img")
    // Mostly empty, as a disk is: the file stays small.
    let handle = try FileHandle(forWritingTo: { FileManager.default.createFile(atPath: disk.path, contents: nil); return disk }())
    try handle.truncate(atOffset: 1 << 30)
    try handle.seek(toOffset: 1 << 29)
    handle.write(Data("hello".utf8))
    try handle.close()
    try Data("variables".utf8).write(to: URL(fileURLWithPath: disk.path + ".nvram"))
    let added = try #require(library.add(disk: disk))
    var machine = try #require(library.machines.first { $0.id == added })
    machine.share = "/Users/someone"
    library.update(machine)
    let file = dir.appendingPathComponent("Arch.notvm")
    await library.export(machine, to: file)
    #expect(library.problem == nil)
    let exported = try #require(FileManager.default.attributesOfItem(atPath: file.path)[.size] as? Int)
    #expect(exported < 1 << 20)
    let id = try #require(await library.importMachine(from: file))
    let copy = try #require(library.machines.first { $0.id == id })
    #expect(copy.name == "\(machine.name) 2")
    #expect(copy.share == nil)
    #expect(copy.disk != disk.path)
    #expect(DiskSpace(copy.disk)?.size == 1 << 30)
    let read = try FileHandle(forReadingFrom: URL(fileURLWithPath: copy.disk))
    try read.seek(toOffset: 1 << 29)
    #expect(read.readData(ofLength: 5) == Data("hello".utf8))
    #expect(try String(contentsOfFile: copy.disk + ".nvram", encoding: .utf8) == "variables")
    // Anything else is refused, and leaves nothing behind.
    let other = dir.appendingPathComponent("other.notvm")
    try Data("not a machine".utf8).write(to: other)
    #expect(await library.importMachine(from: other) == nil)
}

@Test @MainActor func aCrashReportIsOfferedOnlyWithTheMessageItCameWith() {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("reports-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: dir) }
    // A library of its own, so that nothing of the user's is read.
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.problem = "A stopped with an error."
    library.crashReport = URL(fileURLWithPath: "/reports/a-2026-12-13-101500.txt")
    // Another message before the first is dismissed: the report of the first is not offered with it.
    library.problem = "Could not start B."
    #expect(library.crashReport == nil)
    library.problem = "A stopped with an error."
    library.crashReport = URL(fileURLWithPath: "/reports/a-2026-12-13-101500.txt")
    library.problem = nil
    #expect(library.crashReport == nil)
}

@Test func theCrashReportShownIsTheOneTheMachineSaidItWrote() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("notvm-reports-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    func report(_ name: String) throws -> URL {
        let url = folder.appendingPathComponent(name)
        try Data("report".utf8).write(to: url)
        return url
    }
    // Another machine, whose disk's name begins with this one's, crashed while this one ran: its report is not this
    // machine's, though it is newer and its name fits.
    _ = try report("ubuntu-server-2026-12-13-101500.txt")
    #expect(Library.crashReport(in: "booting\nnotvm: the disk is busy\n", folder: folder) == nil)
    // This machine says which is its own, the last it said counting.
    let first = try report("ubuntu-2026-12-13-101400.txt")
    let own = try report("ubuntu-2026-12-13-101600.txt")
    let console = "[notvm] a crash report is in \(first.path)\nresetting\n[notvm] a crash report is in \(own.path)\n"
    #expect(Library.crashReport(in: console, folder: folder)?.lastPathComponent == own.lastPathComponent)
    // Lines the guest could print about files elsewhere, or that are not there, are not believed.
    #expect(Library.crashReport(in: "[notvm] a crash report is in /etc/hosts\n", folder: folder) == nil)
    let gone = folder.appendingPathComponent("ubuntu-2026-12-13-101700.txt").path
    #expect(Library.crashReport(in: "[notvm] a crash report is in \(gone)\n", folder: folder) == nil)
}

@MainActor @Test func aBlackScreenIsKnownFromALightOne() throws {
    func picture(_ colour: NSColor) -> NSImage {
        let image = NSImage(size: CGSize(width: 64, height: 40), flipped: false) { rect in
            colour.setFill()
            rect.fill()
            return true
        }
        return image.shrunk(to: CGSize(width: 8, height: 5))
    }
    #expect(picture(.black).lightness < 0.01)
    #expect(picture(.white).lightness > 0.99)
}

@Test func aDiskIsSizedInThePowersOfTwoItIsSetIn() {
    #expect(DiskSpace.capacity(64 << 30).hasPrefix("64"))
    #expect(DiskSpace(NSTemporaryDirectory() + "no-such-disk") == nil)
}

@Test @MainActor func nothingIsLeftBeingOpenedWhenAFileIsNotAMachine() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    let file = dir.appendingPathComponent("broken.notvm")
    try Data("not an archive".utf8).write(to: file)
    #expect(await library.importMachine(from: file) == nil)
    #expect(library.working.isEmpty)
    #expect(library.problem != nil)
}

@Test func aStoppedMachineIsSpokenOfByWhatIsLeftOfIt() {
    let crashed = Library.stopped("Ubuntu", why: "Cannot open the disk.", report: true, thrownAway: false)
    #expect(crashed.title == "“Ubuntu” stopped unexpectedly")
    #expect(crashed.message == "Start it again. If it keeps happening, the crash report says why.")
    let failed = Library.stopped("Ubuntu", why: "Cannot open the disk.", report: false, thrownAway: false)
    #expect(failed.title == "“Ubuntu” stopped with an error")
    #expect(failed.message == "Cannot open the disk.")
    #expect(Library.stopped("Ubuntu", why: nil, report: false, thrownAway: false).message
        == "The Console tab on its page says why.")
    // A throwaway machine is gone, so it is not to be started again, nor does it have a page.
    #expect(Library.stopped("Trying", why: nil, report: false, thrownAway: true).message == "It was thrown away.")
    #expect(Library.stopped("Trying", why: "Cannot open the disk.", report: false, thrownAway: true).message
        == "It was thrown away. Cannot open the disk.")
    #expect(!Library.stopped("Trying", why: nil, report: true, thrownAway: true).message.contains("again"))
}

@Test func aProgramsComplaintReadsAsASentence() {
    #expect(Library.sentence("notvm: the disk is busy\n") == "The disk is busy.")
    #expect(Library.sentence("this machine's screen cannot change size") == "This machine's screen cannot change size.")
    #expect(Library.sentence("Already said.") == "Already said.")
    #expect(Library.sentence("") == "")
}

@Test func cuttingThePowerSaysWhatIsLost() {
    var machine = Machine(name: "m", system: .linux, disk: "/dev/null")
    #expect(machine.lostByCuttingPower.hasPrefix("Work that is not saved"))
    machine.disposable = true
    #expect(machine.lostByCuttingPower == "Everything done since it started is thrown away.")
    machine.throwaway = true
    #expect(machine.lostByCuttingPower.contains("will be deleted"))
}

@Test func onlyAProtectedNetworkHasAPasswordToCheck() {
    #expect(WiFi.couldNotJoin("Home", secured: true).contains("password"))
    #expect(!WiFi.couldNotJoin("Cafe", secured: false).contains("password"))
}

@Test func aPeripheralIsDrawnAsWhatItIs() {
    #expect(Bluetooth.peripheralSymbol(minor: 0x10) == "keyboard")
    #expect(Bluetooth.peripheralSymbol(minor: 0x20) == "computermouse")
    #expect(Bluetooth.peripheralSymbol(minor: 0x30) == "keyboard")
    #expect(Bluetooth.peripheralSymbol(minor: 0x01) == "gamecontroller")
    #expect(Bluetooth.peripheralSymbol(minor: 0x02) == "gamecontroller")
    #expect(Bluetooth.peripheralSymbol(minor: 0x00) == "keyboard")
}

@Test func aShortcutIsSpokenByTheNamesOfItsKeys() {
    #expect(Shortcut(text: "ctrl+option+return").spoken == "Control Option Return")
    #expect(Shortcut(text: "ctrl+cmd+f5").spoken == "Control Command F5")
}

@Test func aMacMachineHasNoSnapshotsOrAdvancedPart() {
    let mac = Machine(name: "m", system: .macos, disk: "/dev/null")
    #expect(MachineTab.tabs(for: mac) == [.general, .hardware, .display, .network, .console])
    #expect(MachineTab.tabs(for: Machine(name: "l", system: .linux, disk: "/dev/null")) == MachineTab.allCases)
}

@Test func theSnapshotTakenBeforeARestoreIsNamedInWords() {
    #expect(SnapshotsView.title(of: "before-restore") == "Before a restore")
    #expect(SnapshotsView.title(of: "before-restore-2") == "Before a restore · 2")
    #expect(SnapshotsView.title(of: "before-postgres-17") == "before-postgres-17")
}

@Test @MainActor func snapshotsThatCannotBeReadAreNotSaidToBeNone() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let helpers = dir.appendingPathComponent("target/release")
    try FileManager.default.createDirectory(at: helpers, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    // A stand-in for the command line: it lists nothing, or fails for a disk that has a `.fail` beside it.
    let tool = helpers.appendingPathComponent("notvm")
    try Data("#!/bin/sh\n[ ! -f \"$2.fail\" ] || { echo 'notvm: no' >&2; exit 1; }\n".utf8).write(to: tool)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    setenv("NOTVM_ROOT", dir.path, 1)
    let library = Library()
    // Read by the library as it is made; no other test is to see it.
    unsetenv("NOTVM_ROOT")

    let disk = dir.appendingPathComponent("disk.img")
    try Data(count: 512).write(to: disk)
    let there = Machine(name: "there", system: .linux, disk: disk.path)
    await library.loadSnapshots(there)
    #expect(library.snapshots[there.id] == [])

    let gone = Machine(name: "gone", system: .linux, disk: dir.appendingPathComponent("unplugged.img").path)
    await library.loadSnapshots(gone)
    #expect(library.snapshots[gone.id] == nil)

    try Data().write(to: URL(fileURLWithPath: disk.path + ".fail"))
    await library.loadSnapshots(there)
    #expect(library.snapshots[there.id] == nil)
    #expect(library.problem == "No.")
}


/// A `.notvm` archive made by hand, as someone out to harm would make one.
private func archive(in dir: URL, name: String, settings: Machine, disk: (URL) throws -> Void) throws -> URL {
    let staging = dir.appendingPathComponent("staging-\(name)")
    try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
    try JSONEncoder().encode(settings).write(to: staging.appendingPathComponent(Library.exportedSettings))
    try disk(staging.appendingPathComponent(settings.disk))
    let file = dir.appendingPathComponent("\(name).notvm")
    let tar = Process()
    tar.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
    tar.arguments = ["-c", "-f", file.path, "-C", staging.path, "."]
    try tar.run()
    tar.waitUntilExit()
    return file
}

@Test func anImportedMachineKeepsItsSizesAndNothingThatLetsItOut() {
    var hostile = Machine(name: "Hostile", system: .linux, disk: "d.img")
    hostile.cpus = 4000
    hostile.memoryGB = 100_000
    hostile.width = 1
    hostile.share = "/Users/victim"
    hostile.shareWritable = true
    hostile.installer = "/Users/victim/secret.iso"
    hostile.secondDisk = "/Users/victim/disk.img"
    hostile.helper = true
    hostile.printing = true
    hostile.printingOpens = true
    hostile.microphone = true
    hostile.camera = true
    hostile.stealth = true
    hostile.identity = Identity(model: "Dell XPS 15", serial: "typed", gpu: "typed")
    hostile.startWithApp = true
    hostile.throwaway = true
    hostile.disposable = true
    hostile.immersion = ImmersiveChoices()
    hostile.advanced = Machine.Developer(forward: "22:22", mac: "aa:bb:cc:dd:ee:ff", profile: "/etc/passwd",
                                         usbDevice: "05ac:8600", options: "--share-rw /")
    let clean = hostile.imported()
    #expect(clean.name == "Hostile" && clean.system == .linux)
    #expect(clean.cpus <= ProcessInfo.processInfo.processorCount)
    #expect(clean.memoryGB <= max(Machine.mostMemoryGB, 2))
    #expect(clean.width >= 640)
    #expect(clean.share == nil && clean.shareWritable == nil && clean.installer == nil && clean.secondDisk == nil)
    #expect(clean.printingOpens == nil)
    #expect([clean.helper, clean.printing, clean.microphone, clean.camera, clean.startWithApp,
             clean.throwaway, clean.disposable] == Array(repeating: nil, count: 7))
    // Hiding and the laptop passed for let nothing out, and the system inside saw them; typed names are not carried.
    #expect(clean.stealth == true)
    #expect(clean.identity == Identity(model: "Dell XPS 15"))
    var unknown = hostile
    unknown.identity = Identity(model: "No Such Laptop")
    #expect(unknown.imported().identity == nil)
    // Nothing in a name that a terminal would act on, or that changes how the words around it read.
    unknown.name = "Deb\u{3}\u{1b}ian\r\n\u{202e}12 👩‍💻"
    #expect(unknown.imported().name == "Debian12 👩‍💻")
    unknown.name = "\n\u{7}"
    #expect(unknown.imported().name == "Imported machine")
    #expect(clean.immersion == nil && clean.developer == nil)
    // What a machine may not reach stays so.
    #expect(clean.reach == nil && clean.offline == nil)
    var confined = hostile
    confined.reach = .hostOnly
    #expect(confined.imported().reach == .hostOnly && confined.imported().offline == nil)
    #expect(confined.imported().arguments(firmware: "f", capture: "c").contains("--host-only"))
    confined.offline = true
    #expect(confined.imported().arguments(firmware: "f", capture: "c").contains("--no-net"))
    // The private network has other machines on it, which an archive is not to join by itself.
    confined.offline = nil
    confined.reach = .machines
    let apart = confined.imported()
    #expect(apart.reach == .machines && apart.offline == true)
    #expect(!apart.arguments(firmware: "f", capture: "c").contains("--vm-network"))
    // Nothing of what the archive set reaches the program.
    let arguments = clean.arguments(firmware: "f", capture: "c")
    #expect(!arguments.contains("--share-rw") && !arguments.contains("--forward") && !arguments.contains("--usb"))
}

@MainActor @Test func anArchiveWhoseDiskIsALinkIsRefusedAndLeavesNothingBehind() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("import-link-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    let target = dir.appendingPathComponent("precious.txt")
    try Data("mine".utf8).write(to: target)
    let settings = Machine(name: "Link", system: .linux, disk: "disk.img")
    let linked = try archive(in: dir, name: "linked", settings: settings) {
        try FileManager.default.createSymbolicLink(at: $0, withDestinationURL: target)
    }
    #expect(await library.importMachine(from: linked) == nil)
    #expect(library.machines.isEmpty)
    // A link in place of a file beside the disk is as bad.
    let beside = try archive(in: dir, name: "beside", settings: settings) {
        try Data(count: 512).write(to: $0)
        try FileManager.default.createSymbolicLink(at: URL(fileURLWithPath: $0.path + ".nvram"), withDestinationURL: target)
    }
    #expect(await library.importMachine(from: beside) == nil)
    #expect(library.machines.isEmpty)
    #expect(try String(contentsOf: target, encoding: .utf8) == "mine")
    // The same archive with plain files is taken, and with the settings it is allowed.
    var wide = settings
    wide.share = "/Users/victim"
    wide.advanced.options = "--share-rw /"
    let plain = try archive(in: dir, name: "plain", settings: wide) { try Data(count: 512).write(to: $0) }
    let id = try #require(await library.importMachine(from: plain))
    let imported = try #require(library.machines.first { $0.id == id })
    #expect(imported.share == nil && imported.developer == nil)
    #expect(Library.isPlainFile(URL(fileURLWithPath: imported.disk)))
}

@Test func onlyAFileOfItsOwnIsPlain() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("flag-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    #expect(!Library.isPlainFile(dir))
    let file = dir.appendingPathComponent("plain")
    try Data("x".utf8).write(to: file)
    #expect(Library.isPlainFile(file))
    let hard = dir.appendingPathComponent("hard")
    try FileManager.default.linkItem(at: file, to: hard)
    #expect(!Library.isPlainFile(hard))
}

@MainActor @Test func aDiskNamedLikeAnOptionIsExportedAsAFile() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("flag-export-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    let disk = dir.appendingPathComponent("--use-compress-program=false.img")
    try Data(count: 512).write(to: disk)
    let id = try #require(library.add(disk: disk))
    let machine = try #require(library.machines.first { $0.id == id })
    let file = dir.appendingPathComponent("out.notvm")
    await library.export(machine, to: file)
    #expect(library.problem == nil)
    #expect(FileManager.default.fileExists(atPath: file.path))
    #expect(await library.importMachine(from: file) != nil)
}

@MainActor @Test func aLinkIsAskedAboutUnlessLinksAreAllowedOrItOnlyShows() async throws {
    func make(_ verb: String, _ name: String) -> MachineLink { MachineLink(URL(string: "notvm://\(verb)/\(name)")!)! }
    let link = { make("start", $0) }
    let show = make("show", "a")
    #expect(link("a").needsConfirmation(linksAllowed: false))
    #expect(!link("a").needsConfirmation(linksAllowed: true))
    #expect(!show.needsConfirmation(linksAllowed: false))
    for verb in ["stop", "pause", "resume", "screenshot"] {
        #expect(make(verb, "a").needsConfirmation(linksAllowed: false))
    }

    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("links-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
    let library = Library()
    let disk = dir.appendingPathComponent("base.img")
    try Data(count: 512).write(to: disk)
    let id = try #require(library.add(disk: disk))
    var template = try #require(library.machines.first { $0.id == id })
    template.name = "Base"
    template.template = true
    library.update(template)
    // Starting a template says so and starts nothing, which shows whether the link was followed.
    var asked: [MachineLink] = []
    var answer = false
    library.confirmLink = { asked.append($0); return answer }
    var allowed = false
    library.linksAllowed = { allowed }

    await library.follow(link("Base")).value
    #expect(asked.count == 1 && library.problem == nil)
    await library.follow(show).value
    #expect(asked.count == 1)
    answer = true
    await library.follow(link("Base")).value
    #expect(asked.count == 2 && library.problem?.contains("template") == true)

    library.problem = nil
    answer = false
    allowed = true
    await library.follow(link("Base")).value
    #expect(asked.count == 2 && library.problem?.contains("template") == true)
}

@Test func aProcessThatIsNotOneMachineIsNeverTakenForOne() {
    // 0 and -1 would be signalled as groups, 1 is launchd, and a negative number is a group too.
    for pid in [0, 1, -1, -500] { #expect(Control.Status("running \(pid) /tmp/a disk.img") == nil) }
    #expect(Control.Status("running 2 /tmp/a disk.img")?.pid == 2)
    #expect(!Control.isMachine(0) && !Control.isMachine(1) && !Control.isMachine(-1))
    // This test run is a program, but not one that runs machines.
    #expect(!Control.isMachine(getpid()))
    #expect(!Control.isMachine(Int32.max))
    #expect(Control.isMachineProgram("/Applications/notvm.app/Contents/Helpers/notvm"))
    #expect(Control.isMachineProgram("/x/notvm-mac"))
    #expect(!Control.isMachineProgram("/bin/sleep") && !Control.isMachineProgram("/x/notvm-evil"))
}

@Test func theLibraryFolderIsMadeForThePersonAlone() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("folder-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: dir) }
    func mode(_ url: URL) throws -> Int { (try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? Int) ?? -1 }
    let fresh = dir.appendingPathComponent("a/b")
    Library.prepare(fresh, tighten: false)
    #expect(try mode(fresh) == 0o700)
    // One that is there already is somebody's choice, unless it is the app's own.
    let open = dir.appendingPathComponent("open")
    try FileManager.default.createDirectory(at: open, withIntermediateDirectories: true)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: open.path)
    Library.prepare(open, tighten: false)
    #expect(try mode(open) == 0o755)
    Library.prepare(open, tighten: true)
    #expect(try mode(open) == 0o700)
}

@Test func theSocketsAreLookedForInTmpAndThenInTheUsersCaches() throws {
    #expect(Control.socketFolders(user: 501, caches: "/var/folders/ab/c/C/") == ["/tmp/notvm-501", "/var/folders/ab/c/C/notvm"])
    #expect(Control.socketFolders(user: 501, caches: nil) == ["/tmp/notvm-501"])
    let caches = try #require(Control.userCacheFolder())
    #expect(caches.hasPrefix("/") && !Control.socketFolders().isEmpty)
    // The same test of a folder as notvm makes: ours, and closed to others.
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("sockets-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: dir) }
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true,
                                            attributes: [.posixPermissions: 0o755])
    #expect(!Control.isPrivate(dir.path))
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: dir.path)
    #expect(Control.isPrivate(dir.path))
}

@Test func theSSHCommandComesFromThePortThatLeadsToPort22() throws {
    var machine = Machine(name: "Dev", system: .linux, disk: "/dev/null")
    #expect(machine.sshPort == nil && machine.sshCommand() == nil)
    machine.advanced.forward = "8080:80, 2200:22"
    #expect(machine.sshPort == 2200)
    let alias = "notvm-" + machine.id.uuidString.prefix(8).lowercased()
    #expect(machine.sshCommand() == "ssh -p 2200 -o HostKeyAlias=\(alias) 127.0.0.1")
    machine.sshUser = "ethan"
    #expect(machine.sshCommand() == "ssh -p 2200 -o HostKeyAlias=\(alias) ethan@127.0.0.1")
    // A name that a shell would read is left out, not passed on.
    for name in ["a;rm -rf ~", "$(id)", "-oProxyCommand=x", "a b", ""] {
        machine.sshUser = name
        #expect(machine.sshCommand() == "ssh -p 2200 -o HostKeyAlias=\(alias) 127.0.0.1")
    }
    #expect(machine.sshScript() == "#!/bin/sh\nexec ssh -p 2200 -o HostKeyAlias=\(alias) 127.0.0.1\n")
    // Not a guest port 22 that is not one, and no ports at all where the machine has no network or is a Mac.
    machine.advanced.forward = "2222:2222, x:22, 70000:22, 22:22:22"
    #expect(machine.sshPort == nil)
    machine.advanced.forward = "2222:22"
    machine.offline = true
    #expect(machine.sshCommand() == nil)
    #expect(Machine(name: "m", system: .macos, disk: "/dev/null").canForwardPorts == false)
}

@Test func theSSHPortOfferedIsOneNoOtherForwardUses() {
    var machine = Machine(name: "Dev", system: .windows, disk: "/dev/null")
    #expect(machine.sshPortToOffer == 2222 && machine.forwardingForSSH() == "2222:22")
    machine.advanced.forward = "2222:80, 2223:81"
    #expect(machine.sshPortToOffer == 2224)
    #expect(machine.forwardingForSSH() == "2222:80, 2223:81, 2224:22")
    machine.advanced.forward = "8080:80,"
    #expect(machine.forwardingForSSH() == "8080:80, 2222:22")
    machine.advanced.forward = machine.forwardingForSSH()
    #expect(machine.sshPort == 2222)
}

@Test func everyColourAMachineCanBeGivenCanBeSeenOnLightAndDark() {
    #expect(MachineLook.accents.count == Set(MachineLook.accents.map(\.id)).count)
    for accent in MachineLook.accents {
        // WCAG's 3:1 for what is not text, on the window of each appearance.
        #expect(MachineLook.contrast(accent.hex, MachineLook.paper) >= 3, "\(accent.id) on light")
        #expect(MachineLook.contrast(accent.hex, MachineLook.night) >= 3, "\(accent.id) on dark")
        // And the tick drawn on it can be read.
        let ink: UInt32 = MachineLook.whiteInk(on: accent.hex) ? 0xFFFFFF : 0x000000
        #expect(MachineLook.contrast(accent.hex, ink) >= 3, "\(accent.id) tick")
    }
    #expect(MachineLook.contrast(0xFFFFFF, 0x000000) > 20.9)
    #expect(MachineLook.contrast(0x777777, 0x777777) == 1)
}

@Test func everySymbolAMachineCanBeGivenExists() {
    for glyph in MachineLook.glyphs {
        #expect(NSImage(systemSymbolName: glyph.name, accessibilityDescription: nil) != nil, "\(glyph.name)")
    }
}

@Test func aMachinesLookIsKeptAndAnUnknownOneIsAsNone() throws {
    var machine = Machine(name: "Look", system: .linux, disk: "/dev/null")
    #expect(machine.accentColour == nil && machine.symbolName == symbol(.linux))
    machine.accent = "teal"
    machine.glyph = "server.rack"
    #expect(machine.accentColour?.id == "teal" && machine.symbolName == "server.rack")
    let copy = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(machine))
    #expect(copy == machine)
    // A colour or symbol from a newer version of the app, or from nowhere, is none.
    machine.accent = "chartreuse"
    machine.glyph = "../../etc"
    #expect(machine.accentColour == nil && machine.symbolName == symbol(.linux))
    // A list saved before there were any still reads.
    let old = #"[{"id":"2B0F6B9F-6C57-4E2A-93C6-4B7B1D5F8A10","name":"Old","system":"Linux","disk":"/d.img","cpus":2,"memoryGB":2,"width":1280,"height":800,"sound":true,"graphics":true,"acceleration":false}]"#
    let machines = try JSONDecoder().decode([Machine].self, from: Data(old.utf8))
    #expect(machines[0].accent == nil && machines[0].glyph == nil)
    #expect(MachineLook.menuImage(symbol: "server.rack", accent: MachineLook.accent("teal"))?.isTemplate == false)
}

@Test func aMachineNamedLikeAnOptionIsOnlyEverTheValueOfTitle() {
    for name in ["-x", "--window", "--share-rw", "-"] {
        let machine = Machine(name: name, system: .linux, disk: "l.img")
        let args = arguments(machine)
        let at = args.firstIndex(of: "--title")!
        #expect(args[at + 1] == name)
        // The notvm command line takes the word after --title as its value, whatever it looks like.
        #expect(at + 1 < args.count)
    }
}

@Test func aMachinesAnswerToPortsIsRead() {
    #expect(Control.ports(in: "ports")?.isEmpty == true)
    let found = Control.ports(in: "ports 2222:22 8080:80")
    #expect(found?.map(\.host) == [2222, 8080] && found?.map(\.guest) == [22, 80])
    #expect(Control.ports(in: "ok") == nil)
    #expect(Control.ports(in: "portsx 1:2") == nil)
    #expect(Control.ports(in: "ports 0:22") == nil)
    #expect(Control.ports(in: "ports 22") == nil)
    #expect(Control.ports(in: "ports 70000:22") == nil)
}

@Test func theSSHCommandTakesThePortTheMachineReportsWhenItIsGiven() {
    let machine = Machine(name: "Dev", system: .linux, disk: "/dev/null")
    let alias = "notvm-" + machine.id.uuidString.prefix(8).lowercased()
    #expect(machine.sshCommand(port: 2301) == "ssh -p 2301 -o HostKeyAlias=\(alias) 127.0.0.1")
}

@Test func startedPinnedAndTaggedSurviveASaveAndAnOldFileStillReads() throws {
    var machine = Machine(name: "Dev", system: .linux, disk: "d.img")
    machine.lastStarted = Date(timeIntervalSince1970: 1_800_000_000)
    machine.pinned = true
    machine.tags = ["work", "testing"]
    let copy = try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(machine))
    #expect(copy == machine)
    #expect(copy.tags == ["work", "testing"] && copy.pinned == true && copy.lastStarted == machine.lastStarted)
    let old = try JSONDecoder().decode(Machine.self, from: Data(#"{"id":"\#(UUID().uuidString)","name":"o","system":"Linux","disk":"o.img","cpus":2,"memoryGB":4,"width":1920,"height":1200,"sound":true,"graphics":true,"acceleration":false}"#.utf8))
    #expect(old.lastStarted == nil && old.pinned == nil && old.tags == nil)
}
