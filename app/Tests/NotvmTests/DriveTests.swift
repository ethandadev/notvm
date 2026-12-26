import Foundation
import Testing

@testable import Notvm

/// A running machine that says yes, or `answer`, to everything, and keeps what it was asked.
@MainActor
private final class Plugged {
    let keep: Keep
    let machine: Machine
    var answer = "ok"
    private(set) var asked: [String] = []

    init(_ name: String, installer: String? = nil) throws {
        keep = try Keep(name)
        var machine = Machine(name: "Debian \(name)", system: .linux, disk: try keep.file("a.img").path)
        if let installer { machine.installer = try keep.file(installer).path }
        try keep.add(machine)
        self.machine = machine
        keep.library.noteLaunch(of: machine)
        // Weak: the app may still ask something after the test has gone.
        keep.library.control = { [weak self] _, request, _ in
            self?.asked.append(request)
            return self?.answer
        }
        run(4242)
    }

    func run(_ process: Int32) {
        keep.library.apply([machine.id: Control.Status("running \(process) \(machine.disk)")!])
    }

    var names: [String] { keep.library.drives(of: machine.id).map { ($0.path as NSString).lastPathComponent } }
}

@MainActor @Suite struct DriveTests {
    @Test func aDriveIsListedFromAttachingToEjecting() async throws {
        let plugged = try Plugged("drive", installer: "setup.iso")
        let stick = try plugged.keep.file("stick.img")
        await plugged.keep.library.attachDrive(stick, to: plugged.machine.id)
        #expect(plugged.asked == ["attach \(stick.path)"])
        #expect(plugged.names == ["setup.iso", "stick.img"])
        #expect(plugged.keep.library.drives(of: plugged.machine.id).map(\.writable) == [false, true])
        for drive in plugged.keep.library.drives(of: plugged.machine.id) {
            await plugged.keep.library.ejectDrive(drive, from: plugged.machine.id)
        }
        #expect(plugged.names.isEmpty)
        #expect(plugged.keep.library.problem == nil)
    }

    @Test func aNewRunHasOnlyWhatItWasStartedWith() async throws {
        let plugged = try Plugged("rerun", installer: "setup.iso")
        await plugged.keep.library.attachDrive(try plugged.keep.file("stick.img"), to: plugged.machine.id)
        await plugged.keep.library.ejectDrive(plugged.keep.library.drives(of: plugged.machine.id)[0],
                                              from: plugged.machine.id)
        #expect(plugged.names == ["stick.img"])
        plugged.run(4243)
        #expect(plugged.names == ["setup.iso"])
    }

    @Test func aDriveWhoseFileHasGoneIsStillOneTheMachineWritesTo() async throws {
        let plugged = try Plugged("moved")
        let stick = try plugged.keep.file("stick.img")
        await plugged.keep.library.attachDrive(stick, to: plugged.machine.id)
        try FileManager.default.removeItem(at: stick)
        #expect(plugged.keep.library.drives(of: plugged.machine.id).map(\.writable) == [true])
    }

    @Test func theRecordOfDrivesGoesWithTheMachine() async throws {
        let plugged = try Plugged("forgotten")
        await plugged.keep.library.attachDrive(try plugged.keep.file("stick.img"), to: plugged.machine.id)
        let record = plugged.keep.library.driveFile(of: plugged.machine.id)
        #expect(FileManager.default.fileExists(atPath: record.path))
        plugged.keep.library.forget(plugged.machine)
        #expect(!FileManager.default.fileExists(atPath: record.path))
    }

    @Test func theDisksOfMachinesAreNotAttached() async throws {
        let plugged = try Plugged("own")
        var other = Machine(name: "Other", system: .linux, disk: try plugged.keep.file("other.img").path)
        other.secondDisk = try plugged.keep.file("data.img").path
        try plugged.keep.add(other)
        for file in [plugged.machine.disk, other.disk, other.secondDisk!] {
            plugged.keep.library.problem = nil
            await plugged.keep.library.attachDrive(URL(fileURLWithPath: file), to: plugged.machine.id)
            #expect(plugged.keep.library.problem != nil)
        }
        #expect(plugged.asked.isEmpty)
    }

    @Test func whatTheMachineSaysAgainstItIsShownAndNothingIsListed() async throws {
        let plugged = try Plugged("refused")
        let stick = try plugged.keep.file("stick.img")
        plugged.answer = "no USB port is free"
        await plugged.keep.library.attachDrive(stick, to: plugged.machine.id)
        #expect(plugged.keep.library.problem == "No USB port is free. Eject a drive first.")
        #expect(plugged.names.isEmpty)
        #expect(Library.driveComplaint("/tmp/x.img is in use by another notvm") == "Another machine is using that image.")
    }
}
