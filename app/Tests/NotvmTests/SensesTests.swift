import Foundation
import Testing

@testable import Notvm

private func linux(_ disk: String = "/tmp/a.img") -> Machine { Machine(name: "a", system: .linux, disk: disk) }

@Test func theSensorAndTheFanAreOffUntilAsked() {
    #expect(linux().senseOptions.isEmpty)
    var one = linux()
    (one.lightSensor, one.fanNoise) = (true, true)
    #expect(one.senseOptions == ["--light-sensor", "--fan-noise"])
    #expect(one.arguments(firmware: "/f", capture: "/c").contains("--light-sensor"))
    // `notvm` refuses the sensor on a hidden machine and on one without USB; the fan is only heard on the Mac.
    var hidden = one
    hidden.stealth = true
    #expect(hidden.senseOptions == ["--fan-noise"])
    var bare = one
    bare.system = .custom
    bare.hardware.usb = false
    #expect(bare.senseOptions == ["--fan-noise"])
    one.system = .macos
    #expect(one.senseOptions.isEmpty)
}

@Test func onlyAMachineOfHardwareFiveCanHaveTheSensor() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("senses-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let disk = folder.appendingPathComponent("a.img").path
    let machine = linux(disk)
    #expect(!machine.hasHardwareForLightSensor, "no disk")
    // Nothing has run on it or been written to it: it gets the newest hardware when it first starts.
    #expect(FileManager.default.createFile(atPath: disk, contents: nil))
    let file = try FileHandle(forWritingTo: URL(fileURLWithPath: disk))
    defer { try? file.close() }
    try file.truncate(atOffset: 1 << 20)
    #expect(machine.hasHardwareForLightSensor)
    // An imported system, or a disk of a kind `notvm` never takes for new.
    let imported = folder.appendingPathComponent("b.img").path
    try Data("system".utf8).write(to: URL(fileURLWithPath: imported))
    #expect(!linux(imported).hasHardwareForLightSensor)
    for kind in ["ndisk", "nenc"] {
        let other = folder.appendingPathComponent("c.\(kind)").path
        #expect(FileManager.default.createFile(atPath: other, contents: nil))
        #expect(!linux(other).hasHardwareForLightSensor, "\(kind)")
    }
    try "".write(toFile: disk + ".nvram", atomically: true, encoding: .utf8)
    #expect(!machine.hasHardwareForLightSensor)
    for (identity, fits) in [
        ("00ff\ndefault\nhardware 5\n", true), ("00ff\ndefault\nhardware 6\n", true),
        ("00ff\ndefault\nhardware 4\n", false), ("00ff\ndefault\n", false), ("00ff\nhardware 5\n", false),
    ] {
        try identity.write(toFile: disk + ".identity", atomically: true, encoding: .utf8)
        #expect(machine.hasHardwareForLightSensor == fits, "\(identity)")
    }
}

@Test func theFanIsNoPartOfASavedStateAndTheSensorIs() {
    let started = linux()
    var now = started
    now.fanNoise = true
    #expect(Library.hardwareDiffers(started, now: now))
    #expect(Library.keepingLaunchedHardware(started, now: now).fanNoise == true)
    now = started
    now.lightSensor = true
    #expect(Library.hardwareDiffers(started, now: now))
    #expect(Library.keepingLaunchedHardware(started, now: now).lightSensor == nil)
    now.lightSensor = false
    #expect(!Library.hardwareDiffers(started, now: now))
}
