import Foundation
import Testing
import UserNotifications

@testable import Notvm

@Test func aNotificationCarriesItsMachineAndButtons() {
    let id = UUID()
    let stopped = NotificationRoute.content(title: "Debian", body: "x", id: id.uuidString)
    #expect(stopped.userInfo[NotificationRoute.machineKey] as? String == id.uuidString)
    #expect(stopped.categoryIdentifier == "stopped")
    #expect(NotificationRoute.subject(of: id.uuidString + ".suspend").category == .suspended)
    #expect(NotificationRoute.subject(of: id.uuidString + ".quiet").category == .quiet)
    // A snapshot has no button, and a download is of no machine.
    #expect(NotificationRoute.subject(of: id.uuidString + ".snapshot") == (id, nil))
    #expect(NotificationRoute.subject(of: "debian") == (nil, nil))
    let actions = Dictionary(uniqueKeysWithValues: NotificationRoute.categories.map {
        ($0.identifier, $0.actions.map(\.title))
    })
    #expect(actions == ["stopped": ["Start"], "suspended": ["Resume"], "quiet": ["Suspend", "Show Window"],
                       "shutdown": ["Cancel"], "room": ["Resume", "Storage"], "lowroom": ["Storage"]])
}

@MainActor @Test func anAnswerToANotificationIsCheckedAgainstTheMachineAsItIsNow() throws {
    let keep = try Keep("told")
    let machine = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    let id = machine.id
    let click = UNNotificationDefaultActionIdentifier
    func step(_ action: String, _ about: UUID? = nil) -> NotificationRoute.Step {
        NotificationRoute.step(action, machine: about ?? id, in: library)
    }

    #expect(step(click) == .page(id))
    #expect(step("start") == .start(id))
    #expect(step("resume") == .nothing)
    #expect(step("suspend") == .nothing)
    #expect(step(UNNotificationDismissActionIdentifier) == .nothing)

    library.apply([id: try #require(Control.Status("running 4242 \(machine.disk)"))])
    #expect(step("start") == .nothing)
    #expect(step("suspend") == .suspend(id))
    #expect(step("showWindow") == .machineWindow(id))

    // Busy, or gone, it is left alone.
    library.apply([:])
    library.apply([:])
    library.stillLife = true
    library.pose(id, .init(activity: "Taking snapshot…"))
    #expect(step("start") == .nothing)
    let gone = UUID()
    #expect(step(click, gone) == .nothing)
    #expect(step("start", gone) == .nothing)
    #expect(NotificationRoute.step(click, machine: nil, in: library) == .mainWindow)

    library.perform(.page(id))
    #expect(library.page == .machine(id))
}

@MainActor @Test func aMachineTooBusyToAnswerIsNotTakenForAStoppedOne() throws {
    let keep = try Keep("slow")
    let machine = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    var said: [String] = []
    var alive = true
    library.notify = { _, body, _ in said.append(body) }
    library.appIsInFront = { false }
    library.isMachine = { $0 == 4242 && alive }

    library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
    let since = library.since[machine.id]
    for _ in 0..<5 { library.apply([:]) }
    #expect(library.running == [machine.id])
    #expect(library.since[machine.id] == since)
    #expect(said.isEmpty)

    // Its process gone, it has stopped, and that is said once.
    alive = false
    library.apply([:])
    #expect(library.running.isEmpty)
    #expect(said.count == 1)
}
