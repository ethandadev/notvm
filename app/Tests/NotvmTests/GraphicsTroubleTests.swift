import Foundation
import Testing

@testable import Notvm

private let full = "[notvm] the guest's programs hold 16384 pictures and buffers on the Mac's GPU, 3.9 GB together, "
    + "and get no more now (the most is 16384, or 4.0 GB, and less while the Mac is short of memory). A program "
    + "that stops drawing has to be started again; closing others first makes room"

private func lost(_ name: String) -> String {
    "[notvm] virglrenderer: check_copy_transfer3d_handles: context error reported 10 \"\(name)\" "
        + "Illegal resource 13800"
}

@Test func theEnginesTwoComplaintsAreRead() {
    let log = ["login: root", full, lost("plasmashell"), lost("kwin_wayland"), lost("plasmashell")]
        .joined(separator: "\n")
    #expect(GraphicsTrouble.found(in: log)
        == GraphicsTrouble.Found(full: true, programs: ["plasmashell", "kwin_wayland"]))
}

@Test func otherLinesAreNoTrouble() {
    let log = [
        // Cut in half, as the first line of the end of a log can be.
        String(full.dropFirst(10)), String(lost("plasmashell").dropFirst(3)),
        "[notvm] virglrenderer: vrend_renderer_resource_create: illegal format",
        "[notvm] virglrenderer: context 3 failed to dispatch CREATE_OBJECT: 22",
        "[notvm] virtio-gpu: GPU command 0x207 failed",
        // Not the engine's: something in the machine printing on.
        "kernel: context error reported 10 \"evil\"",
        "[notvm] virglrenderer: context error reported 10 \"cut off",
    ].joined(separator: "\r\n")
    #expect(GraphicsTrouble.found(in: log) == GraphicsTrouble.Found())
}

@Test func aProgramsNameIsMadeHarmless() {
    let long = String(repeating: "a", count: 60)
    let names = [" \u{202E}evil\u{7}\u{2066} ", "\u{200F}\u{1} ", "", long]
    let log = names.map(lost).joined(separator: "\n")
    #expect(GraphicsTrouble.found(in: log).programs == ["evil", String(long.prefix(40))])
}

/// A machine, what was said of it in notifications, and whether the window is there to say it instead.
@MainActor private final class Watched {
    let keep: Keep
    let machine: Machine
    var banners: [(title: String, body: String, id: String)] = []

    init(_ name: String, startedHere: Bool = true, seen: Bool = false) throws {
        keep = try Keep("trouble-\(name)")
        machine = Machine(name: "Trouble \(name)", system: .linux, disk: try keep.file("a.img").path)
        try keep.add(machine)
        keep.library.mainWindowShown = { seen }
        keep.library.notify = { [weak self] in self?.banners.append(($0, $1, $2)) }
        if startedHere { keep.library.processes[machine.id] = Process() }
    }

    func look(_ lines: String...) {
        keep.library.lookForGraphicsTrouble(in: lines.joined(separator: "\n"), of: machine.id)
    }

    var said: [String] { banners.map(\.body) }
    var notices: [Notice] { Notices.shared.items.filter { $0.text.contains("“\(machine.name)”") } }
}

@MainActor @Test func troubleIsSaidInANotificationWhenTheWindowIsNotSeen() throws {
    let watched = try Watched("unseen")
    watched.look(lost("plasmashell"))
    let banner = try #require(watched.banners.first)
    #expect(banner.title == watched.machine.name)
    #expect(banner.id == "\(watched.machine.id.uuidString).graphics")
    #expect(banner.body == "“plasmashell” in “Trouble unseen” lost its 3D graphics and may stop drawing. Start that "
        + "program again. If it is the desktop itself, log out and in.")
    #expect(watched.notices.isEmpty)
}

@MainActor @Test func troubleIsSaidInANoticeWhenTheWindowIsSeenWhichShowsTheConsole() throws {
    let watched = try Watched("seen", seen: true)
    watched.look(lost("plasmashell"))
    #expect(watched.banners.isEmpty)
    let notice = try #require(watched.notices.first)
    #expect(notice.symbol == "exclamationmark.triangle")
    #expect(notice.actions.map(\.title) == ["Show Console"])
    #expect(Notices.shared.wait(of: notice.id).map { $0 >= .seconds(20) } == true)
    Notices.shared.perform(notice)
    #expect(watched.keep.library.page == .machine(watched.machine.id))
    #expect(MachineTab.remembered(for: watched.machine.id) == .console)
}

@MainActor @Test func aMachineFoundRunningIsNotSpokenOfUntilSomethingNewHappens() throws {
    let watched = try Watched("found", startedHere: false)
    watched.look(full, lost("plasmashell"))
    #expect(watched.said.isEmpty)
    watched.look(full, lost("plasmashell"))
    #expect(watched.said.isEmpty)
    watched.look(full, lost("plasmashell"), lost("firefox"))
    #expect(watched.said.count == 1)
    #expect(watched.said[0].hasPrefix("“firefox” in"))
}

@MainActor @Test func aMachineFoundRunningWithNothingWrongIsSpokenOfAtTheNextLook() throws {
    let watched = try Watched("quiet", startedHere: false)
    watched.look("login:")
    watched.look("login:", full)
    #expect(watched.said == ["“Trouble quiet” has used up its 3D memory. Close programs in it that you do not need, "
        + "then start again any that stopped drawing."])
}

@MainActor @Test func eachThingIsSaidOnceAndFiveProgramsAtMost() throws {
    let watched = try Watched("once")
    watched.look(lost("a"), lost("b"))
    watched.look(lost("a"), lost("b"))
    watched.look(full, lost("b"))
    watched.look(full)
    watched.look(lost("c"), lost("d"), lost("e"), lost("f"), lost("g"))
    watched.look(lost("h"))
    #expect(watched.said.count == 3)
    #expect(watched.said[0]
        .hasPrefix("Programs in “Trouble once” lost their 3D graphics and may stop drawing: a and b."))
    #expect(watched.said[1].hasPrefix("“Trouble once” has used up its 3D memory. Close"))
    #expect(watched.said[2].contains(": c, d, and e."))

    // Stopped, and started again.
    watched.keep.library.graphicsTrouble[watched.machine.id] = nil
    watched.look(full, lost("a"))
    #expect(watched.said.count == 4)
    #expect(watched.said[3] == "“Trouble once” has used up its 3D memory, and these lost their 3D graphics: a. Close "
        + "programs in it that you do not need, then start them again.")
}

@MainActor @Test func theFirstTroubleIsSaidWhenTheConsoleWasReadBeforeTheMachineWasFoundRunning() throws {
    let watched = try Watched("early", startedHere: false)
    let library = watched.keep.library
    library.machineLogs = watched.keep.folder
    let log = watched.keep.folder.appendingPathComponent("\(watched.machine.id.uuidString).log")
    try Data("login:\n".utf8).write(to: log)
    // The Console tab is the first to look.
    library.loadConsole(watched.machine.id)
    library.apply([watched.machine.id: try #require(Control.Status("running 4242 \(watched.machine.disk)"))])
    library.readConsoles()
    #expect(watched.said.isEmpty)

    let end = try FileHandle(forWritingTo: log)
    try end.seekToEnd()
    try end.write(contentsOf: Data((lost("plasmashell") + "\n").utf8))
    try end.close()
    library.readConsoles()
    #expect(watched.said.count == 1)
}
