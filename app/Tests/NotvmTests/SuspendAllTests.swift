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
