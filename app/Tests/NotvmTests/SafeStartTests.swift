import AppKit
import Testing

@testable import Notvm

/// A library that can start machines, with a shell script as the engine: it notes what it was given, says `words` and
/// ends with `status`. With a status of nothing it stays up.
@MainActor
final class Engine {
    let keep: Keep
    let library: Library
    private let asked: URL

    init(_ name: String, words: String = "", status: Int? = 0) throws {
        keep = try Keep(name)
        asked = keep.folder.appendingPathComponent("asked")
        let script = """
            #!/bin/sh
            echo "$@" >> "\(asked.path)"
            \(words.isEmpty ? "" : "echo '\(words)' >&2")
            \(status.map { "exit \($0)" } ?? "exec sleep 30")
            """
        for path in ["target/release/notvm", "artifacts/notvm-efi.fd"] {
            let file = keep.folder.appendingPathComponent(path)
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(script.utf8).write(to: file)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        }
        setenv("NOTVM_LIBRARY", keep.library.folder.path, 1)
        setenv("NOTVM_ROOT", keep.folder.path, 1)
        library = Library()
        unsetenv("NOTVM_ROOT")
    }

    func add(_ name: String, change: (inout Machine) -> Void = { _ in }) throws -> Machine {
        var machine = Machine(name: name, system: .linux, disk: try keep.file("\(name).img").path)
        change(&machine)
        #expect(library.reinsert(machine, at: library.machines.count))
        return machine
    }

    /// The command lines the engine was run with.
    var runs: [String] { (keep.read(asked.path) ?? "").split(separator: "\n").map(String.init) }

    func ran(_ count: Int = 1) async throws {
        try await until("the engine to run \(count) times") { runs.count >= count && library.processes.isEmpty }
    }

    func stop() { library.processes.values.forEach { $0.terminate() } }
}

/// Everything that makes a machine more than plain.
private func busyMachine() -> Machine {
    var machine = Machine(name: "Busy", system: .linux, disk: "/fixture/1.img")
    (machine.width, machine.height) = (3456, 2234)
    (machine.monitors, machine.acceleration, machine.vulkan) = (2, true, true)
    (machine.microphone, machine.camera, machine.fingerprint, machine.gamepad) = (true, true, true, true)
    (machine.touchpad, machine.fullScreen, machine.immersive) = (true, true, true)
    machine.installer = "/fixture/a.iso"
    machine.secondDisk = "/fixture/data.ndisk"
    machine.identity = Identity(model: nil)
    var developer = Machine.Developer()
    developer.mac = "02:00:00:00:00:01"
    developer.profile = "/fixture/own.profile"
    developer.usbDevice = "1050:0407"
    developer.options = "--nested --nvram /fixture/vars --screen 9x9"
    developer.capture = true
    developer.startDate = Date(timeIntervalSince1970: 1_000_000_000)
    machine.developer = developer
    return machine
}

@Test func aSafeStartIsPlainAndKeepsWhatTheMachineIs() {
    let machine = busyMachine()
    let line = machine.safelyStarted.arguments(firmware: "f", capture: "c").joined(separator: " ")
    #expect(line.contains("--screen 1280x800"))
    for gone in ["--monitors", "--microphone", "--camera", "--fingerprint", "--gamepad", "touchpad", "--fullscreen",
                 "--immersive", "--usb 1050", "--nested", "--pcap", "--clock"] {
        #expect(!line.contains(gone), "\(gone)")
    }
    for kept in ["--firmware f", "--disk /fixture/1.img", "--second-disk /fixture/data.ndisk", "--mac 02:00:00:00:00:01",
                 "--profile /fixture/own.profile", "--usb-image /fixture/a.iso", "--nvram /fixture/vars", "--gpu"] {
        #expect(line.contains(kept), "\(kept)")
    }
    #expect(!machine.safelyStarted.acceleration)
    #expect(machine.safelyStarted.cpus == machine.cpus && machine.safelyStarted.memoryGB == machine.memoryGB)
}

/// Typed options that say what the machine is, or what it is kept from, hold in a safe start too.
@Test func aSafeStartKeepsTypedOptionsThatTheSystemOrThePersonRelyOn() {
    #expect(Machine.keptBySafeStart("--no-net --nested --no-tpm --screen 9x9 --mac 02:00:00:00:00:02 --stealth --disposable")
        == "--no-net --no-tpm --mac 02:00:00:00:00:02 --stealth --disposable")
    #expect(Machine.keptBySafeStart("--nvram a --cpus 3 --nvram b") == "--nvram a --nvram b")
    #expect(Machine.keptBySafeStart("--nested --nvram") == "")
}

/// What a safe run was made with is never written into the machine, whatever puts launched hardware back.
@Test func nothingOfASafeStartIsPutBack() {
    let machine = busyMachine()
    #expect(Library.keepingLaunchedHardware(machine.safelyStarted, now: machine) == machine)
    #expect(!Library.hardwareDiffers(machine.safelyStarted, now: machine))
}

@Test func aListSavedWithoutTheNewFieldStillReads() throws {
    let data = try JSONEncoder().encode(Machine(name: "Old", system: .linux, disk: "d"))
    #expect(!String(decoding: data, as: UTF8.self).contains("safeStart"))
    #expect(try JSONDecoder().decode(Machine.self, from: data).safeStart == nil)
}

@MainActor @Suite(.serialized) struct SafeStartRunTests {
    @Test func theSavedMachineIsNotChangedAndTheNextStartIsOrdinary() async throws {
        let engine = try Engine("safe-next")
        let machine = try engine.add("One") { $0.width = 2560; $0.height = 1600 }
        engine.library.safeStart(machine)
        try await engine.ran()
        #expect(engine.runs[0].contains("--screen 1280x800"))
        #expect(!engine.runs[0].contains("--dpi"))
        #expect(engine.library.machines.first?.width == 2560)
        #expect(engine.library.machines.first?.safeStart == nil)
        #expect(engine.library.start(machine))
        try await engine.ran(2)
        #expect(engine.runs[1].contains("--screen 2560x1600"))
    }

    @Test func aRunningOneSaysSoAndOneSuspendedResumesAsItWas() async throws {
        let engine = try Engine("safe-running", status: nil)
        defer { engine.stop() }
        let machine = try engine.add("One") { $0.width = 2560 }
        engine.library.safeStart(machine)
        #expect(engine.library.isSafeRun(machine))
        #expect(engine.library.changesWaiting(machine) == false)
        #expect(engine.library.whyNotForked(machine.id)?.contains("safe start") == true)
        #expect(!engine.library.canSafeStart(machine))
        engine.stop()
        try await until("it to end") { engine.library.processes.isEmpty }

        // As a suspend leaves it: the saved state and the record of the run.
        try engine.keep.file("One.img.suspend")
        engine.library.noteLaunch(of: machine.safelyStarted)
        try? FileManager.default.removeItem(atPath: machine.disk + ".suspend")
        engine.library.noteLaunch(of: machine.safelyStarted)
        try engine.keep.file("One.img.suspend")
        engine.library.running = []
        #expect(!engine.library.canSafeStart(machine))
        #expect(engine.library.isSafeRun(machine))
        #expect(engine.library.toStart(machine, safe: false).width == 1280)
    }

    /// Memory given to it during the safe run waits for an ordinary start: the saved state has the old size.
    @Test func aSuspendedSafeRunResumesWithTheHardwareItHad() async throws {
        let engine = try Engine("safe-changed")
        let machine = try engine.add("One") { ($0.cpus, $0.memoryGB) = (1, 2) }
        engine.library.noteLaunch(of: machine.safelyStarted)
        var changed = machine
        (changed.cpus, changed.memoryGB, changed.name) = (2, 4, "Renamed")
        engine.library.update(changed)
        try engine.keep.file("One.img.suspend")
        let resumed = engine.library.toStart(changed, safe: false)
        #expect((resumed.cpus, resumed.memoryGB, resumed.width) == (1, 2, 1280))
        #expect(resumed.safeStart == true && resumed.name == "Renamed")
        #expect(engine.library.start(changed))
        try await engine.ran()
        #expect(engine.runs[0].contains("--cpus 1 --mem 2048"))
        #expect(engine.library.machines.first?.memoryGB == 4)
    }

    @Test func aSafeStartThatFailsIsNotOfferedAgain() async throws {
        let engine = try Engine("safe-again", words: "notvm: no", status: 1)
        let machine = try engine.add("One")
        engine.library.safeStart(machine)
        try await until("it to say so") { engine.library.problem != nil }
        #expect(engine.library.problemSafeStart == nil)
        #expect(engine.library.problem == "No.")
    }
}
