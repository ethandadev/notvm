import AppKit
import Testing

@testable import Notvm

/// Three running machines, of which the last cannot be suspended, and what their sockets were asked.
@MainActor
private final class Three {
    let keep: Keep
    var machines: [Machine] = []
    /// The disks that refuse to be suspended.
    var refusing: Set<String> = []
    private(set) var asked: [String] = []
    private var writing = 0
    private(set) var mostAtOnce = 0

    init(_ name: String) throws {
        keep = try Keep(name)
        for (place, title) in ["One", "Two", "Scratch"].enumerated() {
            var machine = Machine(name: title, system: .linux, disk: try keep.file("\(place).img").path)
            if title == "Scratch" { machine.disposable = true }
            try keep.add(machine)
            machines.append(machine)
        }
        keep.library.apply(Dictionary(uniqueKeysWithValues: try machines.enumerated().map { place, machine in
            (machine.id, try #require(Control.Status("running \(4242 + place) \(machine.disk)")))
        }))
        keep.library.stillLife = true
        keep.library.mainWindowShown = { true }
        keep.library.control = { [weak self] disk, request, _ in
            guard let self, request == "suspend" else { return "ok" }
            let name = URL(fileURLWithPath: disk).lastPathComponent
            self.asked.append(name)
            self.writing += 1
            self.mostAtOnce = max(self.mostAtOnce, self.writing)
            try? await Task.sleep(for: .milliseconds(30))
            self.writing -= 1
            return self.refusing.contains(name) ? "no room for the saved state" : "ok"
        }
    }
}

@MainActor @Suite(.serialized) struct SuspendAllTests {
    @Test func machinesAreSavedOneAfterAnotherAndThoseThatCannotBeAreNamed() async throws {
        let three = try Three("all")
        #expect(!three.keep.library.canSuspendAll)
        #expect(await three.keep.library.suspendAll().isEmpty)
        #expect(three.asked == ["0.img", "1.img"])
        #expect(three.mostAtOnce == 1)
        #expect(three.keep.library.suspendingAllAt == nil)
        #expect(three.keep.library.suspending.isEmpty)
        #expect(Notices.shared.items.contains { $0.text == "Left running, as they cannot be suspended: Scratch." })
    }

    @Test func aMachineThatIsNotSavedIsNamedAndTheRestStillAre() async throws {
        let three = try Three("fail")
        three.refusing = ["0.img"]
        #expect(await three.keep.library.suspendAll() == ["One"])
        #expect(three.asked == ["0.img", "1.img"])
        #expect(three.keep.library.problem == "Still running: One. No room for the saved state.")
        #expect(three.keep.library.problemTitle == "Not every machine was suspended")
    }

    @Test func aSecondAskingWaitsForTheRoundUnderWay() async throws {
        let three = try Three("twice")
        three.refusing = ["0.img"]
        async let first = three.keep.library.suspendAll()
        while three.asked.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        // As Suspend and Quit does: the answer is that of the round, once it is over.
        let second = await three.keep.library.suspendAll()
        #expect(second == ["One"])
        #expect(three.asked == ["0.img", "1.img"])
        #expect(await first == ["One"])
    }

    @Test func whatIsLeftRunningIsToldWhereItCanBeSeen() async throws {
        let three = try Three("unseen")
        var told: [String] = []
        three.keep.library.mainWindowShown = { false }
        three.keep.library.notify = { _, body, id in told.append("\(id): \(body)") }
        await three.keep.library.suspendAll()
        #expect(told == ["suspend-all: Left running, as they cannot be suspended: Scratch."])
        #expect(NotificationRoute.shownInFront(NotificationRoute.suspendAllID))
        #expect(NotificationRoute.shownInFront(UUID().uuidString + ".snapshot"))
        #expect(NotificationRoute.shownInFront(UUID().uuidString + ".shutdown"))
        #expect(NotificationRoute.shownInFront(UUID().uuidString + ".stuck"))
        #expect(NotificationRoute.shownInFront(UUID().uuidString + ".graphics"))
        #expect(!NotificationRoute.shownInFront(UUID().uuidString))
    }

    @Test func quittingOffersToSuspendOnlyWhenEveryMachineCan() {
        let titles = { (canSuspend: Bool) in AppDelegate.runningAlert(count: 2, canSuspend: canSuspend).buttons.map(\.title) }
        // What Return does is what it did.
        #expect(titles(true) == ["Shut Down and Quit", "Cancel", "Leave Running", "Suspend and Quit"])
        #expect(titles(false) == ["Shut Down and Quit", "Cancel", "Leave Running"])
    }

    /// The question at quitting, in light and dark. Drawn only when NOTVM_ACTION_SNAPSHOTS names a folder.
    @Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]?.isEmpty == false))
    func quitPictures() throws {
        let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]!)
        for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
            let alert = AppDelegate.runningAlert(count: 2, canSuspend: true)
            alert.window.appearance = NSAppearance(named: appearance)
            alert.layout()
            try ActionPictures.write(try #require(alert.window.contentView),
                                     to: out.appendingPathComponent("quit-\(mode).png"))
        }
    }
}

/// A running machine whose socket waits to be let answer a suspend.
@MainActor
private final class Sockets {
    let keep: Keep
    var machines: [Machine] = []
    var asked: [String] = []
    var held = true
    var holds: String?
    /// Machines that are saved and not started again, by the name of their disk.
    private var gone: Set<String> = []
    var suspends: [String] { asked.filter { $0.hasSuffix(" suspend") } }

    init(_ name: String, count: Int = 1) throws {
        keep = try Keep(name)
        for place in 0..<count {
            let machine = Machine(name: "m\(place)", system: .linux, disk: try keep.file("\(place).img").path)
            try keep.add(machine)
            machines.append(machine)
        }
        keep.library.stillLife = true
        keep.library.mainWindowShown = { true }
        keep.library.control = { [weak self] disk, request, _ in
            guard let self else { return nil }
            let name = URL(fileURLWithPath: disk).lastPathComponent
            self.asked.append("\(name) \(request.split(separator: " ")[0])")
            if request == "suspend" {
                while self.held || self.holds == name { try? await Task.sleep(for: .milliseconds(5)) }
                // A machine that has been saved is gone, and answers nothing more.
                return self.gone.insert(name).inserted ? "ok" : nil
            }
            return "ok"
        }
    }

    func run(_ places: [Int]) throws {
        for place in places where !keep.library.running.contains(machines[place].id) { gone.remove("\(place).img") }
        keep.library.apply(Dictionary(uniqueKeysWithValues: try places.map { place in
            (machines[place].id, try #require(Control.Status("running \(4242 + place) \(machines[place].disk)")))
        }))
    }

    func wait(for request: String) async throws {
        for _ in 0..<500 where !asked.contains(request) { try await Task.sleep(for: .milliseconds(5)) }
        #expect(asked.contains(request))
    }
}

@MainActor @Suite(.serialized) struct SuspendUnderWayTests {
    @Test func aSaveAlreadyUnderWayThatWorksIsNotCalledAFailure() async throws {
        let sockets = try Sockets("under-way")
        try sockets.run([0])
        let library = sockets.keep.library
        library.suspend(sockets.machines[0].id)
        try await sockets.wait(for: "0.img suspend")
        async let all = library.suspendAll()
        try await Task.sleep(for: .milliseconds(20))
        sockets.held = false
        #expect(await all.isEmpty)
        // Still counted as running until it has been missed, and not asked again.
        #expect(library.running.contains(sockets.machines[0].id))
        #expect(await library.suspendAll().isEmpty)
        #expect(await library.suspendAndWait(sockets.machines[0].id))
        library.suspend(sockets.machines[0].id)
        try await Task.sleep(for: .milliseconds(20))
        #expect(sockets.suspends == ["0.img suspend"])
    }

    @Test func aMachineStartedDuringARoundIsSavedForWhoeverAsksNext() async throws {
        let sockets = try Sockets("later", count: 2)
        try sockets.run([0])
        let library = sockets.keep.library
        async let first = library.suspendAll()
        try await sockets.wait(for: "0.img suspend")
        try sockets.run([0, 1])
        async let second = library.suspendAll()
        try await Task.sleep(for: .milliseconds(20))
        sockets.held = false
        #expect(await first.isEmpty)
        #expect(await second.isEmpty)
        #expect(sockets.suspends == ["0.img suspend", "1.img suspend"])
    }

    @Test func aMachineResumedDuringARoundIsSavedAgainForWhoeverAsksNext() async throws {
        let sockets = try Sockets("resumed-mid-round", count: 2)
        try sockets.run([0, 1])
        let library = sockets.keep.library
        sockets.held = false
        sockets.holds = "1.img"
        async let first = library.suspendAll()
        try await sockets.wait(for: "1.img suspend")
        // The first is missed twice, and then started again.
        try sockets.run([1])
        try sockets.run([1])
        try sockets.run([0, 1])
        async let second = library.suspendAll()
        try await Task.sleep(for: .milliseconds(20))
        sockets.holds = nil
        #expect(await first.isEmpty)
        #expect(await second.isEmpty)
        #expect(sockets.suspends == ["0.img suspend", "1.img suspend", "0.img suspend"])
    }
}
