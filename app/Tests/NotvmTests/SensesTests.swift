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

/// 1.1 to 1.4 gave the sensor to a machine of any hardware, so the app says nothing against it for an older one.
@Test func aMachineMadeBeforeCanHaveTheSensor() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("senses-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    var machine = linux(folder.appendingPathComponent("a.img").path)
    try "00ff\ndefault\nhardware 4\n".write(toFile: machine.disk + ".identity", atomically: true, encoding: .utf8)
    machine.lightSensor = true
    #expect(machine.canHaveLightSensor)
    #expect(machine.senseOptions == ["--light-sensor"])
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
