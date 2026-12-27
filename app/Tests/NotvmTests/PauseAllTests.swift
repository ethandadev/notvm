import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Running machines with names, and what their sockets were asked.
@MainActor
private final class Held {
    let keep: Keep
    var machines: [Machine] = []
    /// The disks that refuse to be paused or to go on.
    var refusing: Set<String> = []
    private(set) var asked: [String] = []

    var library: Library { keep.library }

    init(_ name: String, _ titles: [String]) throws {
        keep = try Keep(name)
        for title in titles {
            let system: Machine.System = title == "Mac" ? .macos : .linux
            let machine = Machine(name: title, system: system, disk: try keep.file("\(title).img").path)
            try keep.add(machine)
            machines.append(machine)
        }
        keep.library.stillLife = true
        keep.library.mainWindowShown = { true }
        keep.library.control = { [weak self] disk, request, _ in
            guard let self else { return nil }
            let name = URL(fileURLWithPath: disk).deletingPathExtension().lastPathComponent
            // What a machine found running is asked besides is not what is looked for here.
            guard request == "pause" || request == "resume" else { return "ok" }
            self.asked.append("\(name) \(request)")
            return self.refusing.contains(name) ? "it is busy" : "ok"
        }
    }

    /// Say which run, and which of those are paused.
    func run(_ titles: [String], paused: Set<String> = []) throws {
        library.apply(Dictionary(uniqueKeysWithValues: try machines.enumerated().filter { titles.contains($1.name) }
            .map { place, machine in
                let state = paused.contains(machine.name) ? "paused" : "running"
                return (machine.id, try #require(Control.Status("\(state) \(4242 + place) \(machine.disk)")))
            }))
    }

    /// The palette's command for it, if it has one.
    func palette() -> PaletteCommand? {
        PaletteCommand.all(in: library, hooks: .init()).first { $0.id == "pause-all" }
    }
}

/// The titles of a menu made of `view` and of its submenus, and those of them that can be chosen.
@MainActor private func titles(of view: some View) -> (all: [String], enabled: [String]) {
    func items(of menu: NSMenu) -> [NSMenuItem] {
        menu.update()
        return menu.items.filter { !$0.isSeparatorItem && !$0.isHidden }.flatMap { item in
            [item] + (item.submenu.map(items) ?? [])
        }
    }
    let items = items(of: NSHostingMenu(rootView: view))
    return (items.map(\.title), items.filter(\.isEnabled).map(\.title))
}

@MainActor @Suite(.serialized) struct PauseAllTests {
    @Test func onlyThoseThatGoOnArePausedAndOnlyPausedOnesGoOn() async throws {
        let held = try Held("pause-some", ["One", "Two", "Mac", "Saving"])
        try held.run(["One", "Two", "Mac", "Saving"], paused: ["Two"])
        // Being suspended, which is held up by a socket that does not answer yet.
        let answered = held.library.control
        var holding = true
        held.library.control = { disk, request, wait in
            guard request == "suspend" else { return await answered(disk, request, wait) }
            while holding { try? await Task.sleep(for: .milliseconds(5)) }
            return "ok"
        }
        held.library.suspend(held.machines[3].id)
        #expect(!held.library.allPaused)
        await held.library.setAllPaused(true)
        #expect(held.asked == ["One pause"])
        try held.run(["One", "Two", "Mac", "Saving"], paused: ["One", "Two"])
        // The macOS one goes on, and the one being saved is not counted.
        #expect(held.library.allPaused)
        await held.library.setAllPaused(false)
        #expect(held.asked == ["One pause", "One resume", "Two resume"])
        holding = false
    }

    @Test func oneThatRefusesDoesNotStopTheOthers() async throws {
        let held = try Held("pause-refused", ["One", "Two"])
        try held.run(["One", "Two"])
        held.refusing = ["One"]
        await held.library.setAllPaused(true)
        #expect(held.asked == ["One pause", "Two pause"])
        #expect(held.library.problemTitle == "“One” could not do that")
        #expect(held.library.problem == "It is busy.")
    }

    @Test func thePaletteSaysWhichWayItGoes() async throws {
        let held = try Held("pause-palette", ["One", "Two", "Mac"])
        try held.run(["One"])
        #expect(held.palette() == nil)
        try held.run(["One", "Two"], paused: ["One"])
        #expect(held.palette()?.title == "Pause All")
        #expect(held.palette()?.symbol == "pause.circle")
        try held.run(["One", "Two"], paused: ["One", "Two"])
        #expect(held.palette()?.title == "Resume All")
        #expect(held.palette()?.symbol == "play.circle")
        held.palette()?.run()
        for _ in 0..<500 where held.asked.count < 2 { try await Task.sleep(for: .milliseconds(5)) }
        #expect(held.asked == ["One resume", "Two resume"])
        let symbols = PaletteCommand.all(in: held.library, hooks: .init())
            .filter { ["pause.circle", "play.circle"].contains($0.symbol) }.map(\.id)
        #expect(symbols == ["pause-all"])
    }

    @Test func nothingIsOfferedWhereNothingCanBePaused() throws {
        let held = try Held("pause-none", ["Mac", "One"])
        try held.run(["Mac"])
        #expect(!held.library.canPauseAll)
        #expect(!held.library.allPaused)
        #expect(held.palette() == nil)
        #expect(PaletteCommand.pauseAll(in: held.library).isEmpty)
    }

    @Test func theMenusOfferItWhileTwoRun() throws {
        let held = try Held("pause-menus", ["One", "Two"])
        let library = held.library
        func machineMenu() -> (all: [String], enabled: [String]) {
            titles(of: MachineCommands(library: library).machineItems)
        }
        func menuBar() -> [String] { titles(of: MenuBarMenu().environment(library)).all }

        try held.run(["One"])
        #expect(machineMenu().all.contains("Pause All"))
        #expect(!machineMenu().enabled.contains("Pause All"))
        #expect(!menuBar().contains("Pause All"))

        try held.run(["One", "Two"])
        #expect(machineMenu().enabled.contains("Pause All"))
        let all = menuBar()
        let place = try #require(all.firstIndex(of: "Pause All"))
        #expect(all[place - 1] == "Suspend All" && all[place + 1] == "Shut Down All")

        try held.run(["One", "Two"], paused: ["One", "Two"])
        #expect(machineMenu().enabled.contains("Resume All"))
        #expect(menuBar().contains("Resume All"))
        #expect(!menuBar().contains("Pause All"))

        library.suspendingAllAt = "One"
        #expect(!machineMenu().enabled.contains("Resume All"))
    }
}
