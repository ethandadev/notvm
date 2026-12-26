import AppKit
import Testing

@testable import Notvm

/// One running machine whose power button and starts are only noted.
@MainActor
private final class Rig {
    let keep: Keep
    var machine: Machine
    private(set) var pressed = 0
    private(set) var started: [UUID] = []
    var library: Library { keep.library }
    private let calls: URL

    init(_ name: String, failingSave: Bool = false, change: (inout Machine) -> Void = { _ in }) throws {
        keep = try Keep(name)
        var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
        change(&machine)
        try keep.add(machine)
        self.machine = machine
        // Stands in for `notvm snapshot`, noting what it was asked.
        calls = keep.folder.appendingPathComponent("calls")
        let script = try keep.file("notvm", """
            #!/bin/sh
            echo "$3" >> "\(calls.path)"
            if [ "$3" = save ]; then
                \(failingSave ? "echo 'notvm: no room for the snapshot' >&2; exit 1" : "echo \"$4\" >> \"\(calls.path).names\"")
            fi
            if [ "$3" = list ] && [ -f "\(calls.path).names" ]; then cat "\(calls.path).names"; fi
            """)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        keep.library.binaryOverride = script
        keep.library.stillLife = true
        keep.library.schedulesItself = false
        keep.library.powerButton = { [weak self] _, _ in self?.pressed += 1 }
        keep.library.launch = { [weak self] _, machine in
            self?.started.append(machine.id)
            return true
        }
        run()
    }

    /// The machine answers, as one running.
    func run(paused: Bool = false) {
        library.apply([machine.id: Control.Status("\(paused ? "paused" : "running") 4242 \(machine.disk)")!])
    }

    /// Nothing answers any more: two looks, and it counts as off.
    func powerOff() {
        library.apply([machine.id: nil].compactMapValues { $0 })
        library.apply([:])
        library.apply([:])
    }

    /// What the stand-in for `notvm` was asked to do with snapshots.
    var asked: [String] { (keep.read(calls.path) ?? "").split(separator: "\n").map(String.init) }

    func settled() async throws {
        try await until("the restart to be over") { library.restarts.isEmpty }
    }
}

@MainActor @Suite(.serialized) struct RestartTests {
    @Test func aCleanShutdownIsFollowedByAStart() async throws {
        let rig = try Rig("clean")
        await rig.library.restart(rig.machine.id)?.value
        #expect(rig.pressed == 1)
        #expect(rig.started.isEmpty)
        #expect(rig.library.restarts[rig.machine.id] != nil)
        rig.powerOff()
        try await rig.settled()
        #expect(rig.started == [rig.machine.id])
        #expect(rig.asked.isEmpty)
        #expect(rig.library.restarts.isEmpty)
    }

    @Test func oneThatDoesNotShutDownIsGivenUpOnAndNotStartedLater() async throws {
        let rig = try Rig("slow")
        let now = SuspendingClock.now
        await rig.library.restart(rig.machine.id, now: now)?.value
        rig.library.advanceRestarts(now: now.advanced(by: Duration.seconds(Restart.patience - 1)))
        #expect(rig.library.restarts[rig.machine.id] != nil)
        rig.library.advanceRestarts(now: now.advanced(by: Duration.seconds(Restart.patience + 1)))
        #expect(rig.library.restarts.isEmpty)
        #expect(rig.library.problemTitle == "“Debian” did not shut down")
        rig.powerOff()
        try await rig.settled()
        #expect(rig.started.isEmpty)
    }

    @Test func anErrorAForcedStopOrTheUsersShutDownStartNothing() async throws {
        for way in ["error", "force", "shutdown", "quit"] {
            let rig = try Rig("way-\(way)")
            await rig.library.restart(rig.machine.id)?.value
            switch way {
            case "error": rig.library.ended(rig.machine.id, status: 1)
            case "force": rig.library.forceStop(rig.machine.id)
            case "shutdown": rig.library.shutDown(rig.machine.id)
            default: rig.library.callOffRestarts()
            }
            #expect(rig.library.restarts.isEmpty, "\(way)")
            if way == "error" {
                #expect(rig.library.problem?.hasSuffix("It was not started again.") == true)
            }
            rig.powerOff()
            try await rig.settled()
            #expect(rig.started.isEmpty, "\(way)")
        }
    }

    @Test func oneThatWasSavedInsteadIsNotResumed() async throws {
        let rig = try Rig("saved")
        await rig.library.restart(rig.machine.id)?.value
        try rig.keep.file("a.img.suspend")
        rig.powerOff()
        try await rig.settled()
        #expect(rig.started.isEmpty)
    }

    @Test func itIsNotOfferedWhereItWouldLoseEverythingOrBeUnheard() throws {
        let rig = try Rig("throwing") { $0.disposable = true }
        #expect(!rig.library.offersRestart(rig.machine))
        #expect(rig.library.restart(rig.machine.id) == nil)
        #expect(rig.pressed == 0)

        let paused = try Rig("paused")
        paused.run(paused: true)
        #expect(paused.library.offersRestart(paused.machine))
        #expect(!paused.library.canRestart(paused.machine))
        paused.run()
        #expect(paused.library.canRestart(paused.machine))
    }

    @Test func theSnapshotIsTakenWhileItIsOffAndThenItStarts() async throws {
        let rig = try Rig("snapshot")
        await rig.library.restart(rig.machine.id, snapshot: true)?.value
        #expect(rig.asked.isEmpty)
        // The stand-in is only run by a library that is not posed.
        rig.library.stillLife = false
        rig.powerOff()
        try await rig.settled()
        #expect(rig.asked.filter { $0 == "save" }.count == 1)
        #expect(rig.started == [rig.machine.id])
        #expect(rig.library.problem == nil)
    }

    @Test func nothingIsTakenWhenItDoesNotShutDown() async throws {
        let rig = try Rig("snapshot-slow")
        let now = SuspendingClock.now
        await rig.library.restart(rig.machine.id, snapshot: true, now: now)?.value
        rig.library.stillLife = false
        rig.library.advanceRestarts(now: now.advanced(by: Duration.seconds(Restart.patience + 1)))
        try await rig.settled()
        #expect(rig.asked.isEmpty)
        #expect(rig.started.isEmpty)
        #expect(rig.library.problem?.hasPrefix("No snapshot was taken") == true)
    }

    /// One that has hung stops answering without having shut down, and still holds its disk.
    @Test func oneThatGoesSilentButKeepsItsDiskIsNeitherSnapshottedNorStarted() async throws {
        let rig = try Rig("snapshot-hung")
        let now = SuspendingClock.now
        await rig.library.restart(rig.machine.id, snapshot: true, now: now)?.value
        rig.library.stillLife = false
        let held = open(rig.machine.disk, O_RDONLY)
        defer { close(held) }
        #expect(flock(held, LOCK_EX | LOCK_NB) == 0)
        rig.powerOff()
        #expect(rig.library.restarts[rig.machine.id] != nil)
        rig.library.advanceRestarts(now: now.advanced(by: Duration.seconds(Restart.patience + 1)))
        try await rig.settled()
        #expect(rig.library.problemTitle == "“Debian” did not shut down")
        #expect(rig.asked.isEmpty)
        #expect(rig.started.isEmpty)
    }

    @Test func aSnapshotThatFailsIsSaidAndTheMachineStillStarts() async throws {
        let rig = try Rig("snapshot-fails", failingSave: true)
        await rig.library.restart(rig.machine.id, snapshot: true)?.value
        rig.library.stillLife = false
        rig.powerOff()
        try await rig.settled()
        #expect(rig.asked.contains("save"))
        #expect(rig.library.problem == "No room for the snapshot.")
        #expect(rig.started == [rig.machine.id])
    }
}

@MainActor @Test func changesWaitForHardwareAndNotForWhatIsOnlyNoted() async throws {
    let keep = try Keep("waiting")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.advanced.forward = "2222:22"
    try keep.add(machine)
    let library = keep.library
    library.stillLife = true
    library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
    // No record of what it was started with: nothing can be said.
    #expect(library.changesWaiting(machine) == nil)
    try JSONEncoder().encode(machine).write(to: library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json"))
    #expect(library.changesWaiting(machine) == false)

    var noted = machine
    noted.name = "Other"
    noted.notes = "n"
    noted.tags = ["work"]
    noted.pinned = true
    noted.sshUser = "ada"
    noted.accent = "teal"
    noted.glyph = "flask"
    noted.lastStarted = .now
    noted.offline = false
    noted.setupScreen = true
    noted.advanced.debugLog = false
    noted.fullScreen = true
    #expect(library.changesWaiting(noted) == false)

    for change: (inout Machine) -> Void in [
        { $0.cpus += 1 }, { $0.memoryGB += 2 }, { $0.share = "/tmp" }, { $0.acceleration = true }, { $0.vulkan = true },
        { $0.stealth = true }, { $0.identity = Identity(model: "x") }, { $0.advanced.options = "--no-audio" },
        { $0.advanced.forward = "" }, { $0.advanced.forward = "2222:22, 8080:80" },
    ] {
        var changed = machine
        change(&changed)
        #expect(library.changesWaiting(changed) == true)
    }

    // A port added and opened while it runs waits for nothing; the machine is first asked what it has open.
    var asked: [String] = []
    library.control = { _, request, _ in
        asked.append(request)
        return request == "ports" ? "ports 2222:22" : "ok"
    }
    var added = machine
    added.advanced.forward = "2222:22, 8080:80"
    library.update(added)
    await library.forwardNewPorts(of: added)?.value
    #expect(asked == ["ports", "forward 8080:80"])
    #expect(library.changesWaiting(added) == false)
}

/// A machine found running may have had ports opened since it started, which the record of its start does not name.
@MainActor @Test func aMachineFoundRunningIsAskedWhichPortsItHasOpen() async throws {
    let keep = try Keep("found-ports")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    machine.advanced.forward = "2222:22"
    try keep.add(machine)
    let library = keep.library
    library.stillLife = true
    try JSONEncoder().encode(machine).write(to: library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json"))
    var added = machine
    added.advanced.forward = "2222:22, 8080:80"
    library.update(added)
    var open = "ports 2222:22 8080:80"
    library.control = { _, _, _ in open }
    let found = [machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))]
    library.apply(found)
    try await until("the machine to be asked its ports") { library.changesWaiting(added) == false }
    #expect(library.changesWaiting(added) == false)

    // Off, and then started outside the app without the second port: what was open before is forgotten.
    library.apply([:])
    library.apply([:])
    #expect(!library.running.contains(machine.id))
    open = "ports 2222:22"
    try JSONEncoder().encode(added).write(to: library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json"))
    library.apply(found)
    try await until("the machine to be asked its ports") { library.changesWaiting(added) == true }
    #expect(library.changesWaiting(added) == true)
}
