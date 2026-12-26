import Foundation
import Testing

@testable import Notvm

private func machine(_ system: Machine.System = .linux) -> Machine {
    var machine = Machine(name: "a", system: system, disk: "/tmp/a.img")
    machine.keyboard = Machine.Keyboard(layout: "de", byCharacter: true)
    (machine.gamepad, machine.fingerprint) = (true, true)
    return machine
}

@Test func theInputOptionsAreAsNotvmTakesThem() {
    #expect(machine().inputOptions == ["--guest-layout", "de", "--keys-by-character", "--gamepad", "--fingerprint"])
    #expect(Machine(name: "b", system: .linux, disk: "/tmp/b.img").inputOptions.isEmpty)
    let args = machine().arguments(firmware: "/f", capture: "/c")
    #expect(args.contains("--gamepad") && args.contains("--fingerprint"))
    // Touch ID has not been tried inside the sandbox, so the app does not insist on it.
    #expect(!args.contains("--sandbox"))
}

@Test func theGameControllerIsTheOrdinaryOneUnlessXInputIsChosen() {
    var one = Machine(name: "b", system: .linux, disk: "/tmp/b.img")
    #expect(one.gamePad == .none)
    one.gamePad = .ordinary
    #expect(one.inputOptions == ["--gamepad"])
    one.gamePad = .xinput
    #expect(one.inputOptions == ["--gamepad-kind", "xinput"])
    var hidden = one
    hidden.stealth = true
    #expect(hidden.inputOptions.isEmpty)
    // The kind is hardware: a running machine takes it at its next start.
    var other = one
    other.gamePad = .ordinary
    #expect(Library.hardwareDiffers(one, now: other))
    one.gamePad = .none
    #expect(one.gamepad == nil && one.xinputGamepad == nil)
}

@Test func aMachineIsNotOfferedWhatItCannotHave() {
    #expect(!machine(.windows).inputOptions.contains("--fingerprint"))
    var hidden = machine()
    hidden.stealth = true
    #expect(!hidden.inputOptions.contains("--gamepad"))
    var bare = machine(.custom)
    bare.hardware.usb = false
    #expect(!bare.inputOptions.contains("--gamepad") && !bare.inputOptions.contains("--fingerprint"))
    #expect(machine(.macos).arguments(firmware: "/f", capture: "/c").allSatisfy { !$0.hasPrefix("--g") })
}

@Test func aNewKeyboardWaitsForTheNextStart() {
    let started = Machine(name: "a", system: .linux, disk: "/tmp/a.img")
    var now = started
    now.keyboard = Machine.Keyboard(layout: "de")
    #expect(Library.hardwareDiffers(started, now: now))
    now.keyboard = Machine.Keyboard(byCharacter: true)
    #expect(Library.hardwareDiffers(started, now: now))
    // A resume takes the new choice all the same.
    #expect(Library.keepingLaunchedHardware(started, now: now).keyboard == now.keyboard)
}

@MainActor @Test func theEnrolledFingersGoWithTheDisk() throws {
    let keep = try Keep("fingers")
    let disk = try keep.file("a.img", in: keep.disks)
    let fingers = try keep.file("a.img.fingerprint", in: keep.disks)
    // A saved state that was being written when the engine was killed goes too.
    let half = try keep.file("a.img.suspend.partial", in: keep.disks)
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: disk.path))
    keep.library.remove(machine.id, trash: true)
    #expect(!FileManager.default.fileExists(atPath: fingers.path))
    #expect(!FileManager.default.fileExists(atPath: half.path))
}

@Test func aTouchpadIsLeftOutWhereNotvmWouldRefuseIt() {
    var usual = machine()
    (usual.touchpad, usual.captureMouse) = (true, true)
    #expect(usual.arguments(firmware: "/f", capture: "/c").contains("touchpad"))
    var hidden = usual
    hidden.stealth = true
    var bare = usual
    bare.system = .custom
    bare.hardware.usb = false
    for one in [hidden, bare] {
        let args = one.arguments(firmware: "/f", capture: "/c")
        #expect(!args.contains("touchpad") && args.contains("mouse"))
    }
}
