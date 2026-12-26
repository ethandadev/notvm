import AppKit
import Foundation
import SwiftUI
import Testing

@testable import Notvm

@Suite struct SendTests {
    @Test func onlyFilesWithSafeNamesAreSent() {
        let files = [URL(fileURLWithPath: "/tmp/a.txt"), URL(string: "https://example.com/x")!,
                     URL(fileURLWithPath: "/tmp/bad\nname")]
        #expect(Library.sendable(files) == ["/tmp/a.txt"])
        // Swift takes the two together for one character, which is neither of them.
        #expect(Library.sendable([URL(fileURLWithPath: "/tmp/bad\r\nname")]).isEmpty)
    }

    @Test func onlyOneImageOnItsOwnAsksWhatItIsFor() {
        func file(_ name: String) -> URL { URL(fileURLWithPath: "/tmp/" + name) }
        for name in ["a.iso", "a.IPSW", "a.img"] { #expect(Library.mayBeForNewMachine([file(name)])) }
        #expect(!Library.mayBeForNewMachine([file("a.txt")]))
        #expect(!Library.mayBeForNewMachine([file("a.iso"), file("b.iso")]))
        #expect(!Library.mayBeForNewMachine([URL(fileURLWithPath: "/tmp/folder.img", isDirectory: true)]))
    }
}

/// A running machine that answers as `answers` says, by the first word of what it is asked, and keeps every request.
@MainActor
private final class Running {
    let keep: Keep
    let machine: Machine
    var answers = ["helper": "helper answering", "send": "ok", "usb-stick": "ok"]
    private(set) var asked: [String] = []

    init(_ name: String, paused: Bool = false) throws {
        keep = try Keep(name)
        var machine = Machine(name: "Debian \(name)", system: .linux, disk: try keep.file("a.img").path)
        machine.helper = true
        try keep.add(machine)
        self.machine = machine
        let status = try #require(Control.Status("\(paused ? "paused" : "running") 4242 \(machine.disk)"))
        keep.library.apply([machine.id: status])
    }

    func ask(_ request: String) -> String? {
        asked.append(request)
        return answers[String(request.prefix { $0 != " " })]
    }

    func deliver(_ files: [URL], sticks: Bool = true) async {
        await keep.library.deliver(files, to: machine.id, sticks: sticks) { _, request, _ in
            self.ask(request)
        }
    }

    func said(_ text: String) -> Bool { Notices.shared.items.contains { $0.text == text } }
}

/// Serialized, since each looks for its own words among the few notices the window keeps.
@MainActor @Suite(.serialized) struct DeliveryTests {
    @Test func theHelperTakesFilesWhenItAnswers() async throws {
        let running = try Running("helper")
        let files = [try running.keep.file("one.txt"), try running.keep.file("two.txt")]
        await running.deliver(files)
        #expect(running.asked == ["helper", "send \(files[0].path)", "send \(files[1].path)"])
        #expect(running.said("Sending 2 files to Downloads"))
        #expect(running.keep.library.problem == nil)
    }

    @Test func aStickTakesThemWhenTheHelperDoesNotAnswer() async throws {
        let running = try Running("stick")
        let folder = running.keep.folder.appendingPathComponent("Photos")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let files = [try running.keep.file("one.txt"), folder]
        for helper in ["helper quiet", "helper off", "unknown request"] {
            running.answers["helper"] = helper
            await running.deliver(files)
            #expect(running.asked.last == "usb-stick ro \(files[0].path)\t\(folder.path)")
        }
        #expect(!running.asked.contains { $0.hasPrefix("send ") })
        let notice = try #require(Notices.shared.items.last {
            $0.text == "Put 2 items on a USB stick named NOTVM in the machine. Some Linux desktops need you to open it yourself."
        })
        Notices.shared.perform(notice)
        for _ in 0..<100 where running.asked.last != "usb-stick eject" { try await Task.sleep(for: .milliseconds(10)) }
        #expect(running.asked.last == "usb-stick eject")
        #expect(running.keep.library.working.isEmpty)
    }

    @Test func anEjectThatFailsDoesNotSayThatFilesCannotBeTaken() async throws {
        let running = try Running("eject")
        running.answers["helper"] = "helper off"
        await running.deliver([try running.keep.file("stuck.txt")])
        let notice = try #require(Notices.shared.items.last { $0.text.contains("stuck.txt") })
        running.answers["usb-stick"] = "no USB stick was made for this machine"
        Notices.shared.perform(notice)
        for _ in 0..<100 where running.keep.library.problem == nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(running.keep.library.problem == "No USB stick was made for this machine.")
        #expect(running.keep.library.problemTitle == "“\(running.machine.name)” could not do that")
    }

    @Test func ejectingIsOfferedOnlyWhileAStickMayBeInTheMachine() async throws {
        let running = try Running("offer")
        let id = running.machine.id
        #expect(!running.keep.library.canEjectSticks(id))
        running.answers["helper"] = "helper off"
        await running.deliver([try running.keep.file("one.txt")])
        #expect(running.keep.library.canEjectSticks(id))
        await running.keep.library.ejectSticks(id) { _, request, _ in running.ask(request) }
        #expect(running.asked.last == "usb-stick eject")
        #expect(running.said("Ejected the USB sticks"))
        #expect(!running.keep.library.canEjectSticks(id))
    }

    @Test func aMachineFoundRunningAtLaunchMayHoldOneUntilItStops() async throws {
        let running = try Running("found")
        let id = running.machine.id
        running.keep.library.noteRunningAtLaunch()
        #expect(running.keep.library.canEjectSticks(id))
        // It has to miss two answers before it counts as stopped.
        running.keep.library.apply([:])
        running.keep.library.apply([:])
        #expect(!running.keep.library.canEjectSticks(id))
        running.keep.library.apply([id: try #require(Control.Status("running 4243 \(running.machine.disk)"))])
        #expect(!running.keep.library.canEjectSticks(id))
    }

    @Test func theOfferToEjectGoesWithTheSticks() async throws {
        let running = try Running("gone")
        let id = running.machine.id
        running.answers["helper"] = "helper off"
        let file = try running.keep.file("gone.txt")
        func offered() -> Int { Notices.shared.items.count { $0.text.contains("gone.txt") } }
        await running.deliver([file])
        await running.deliver([file])
        #expect(offered() == 2)
        await running.keep.library.ejectSticks(id) { _, request, _ in running.ask(request) }
        #expect(offered() == 0)
        // As the machine stops, too.
        await running.deliver([file])
        running.keep.library.apply([:])
        running.keep.library.apply([:])
        #expect(offered() == 0)
    }

    @Test func aFullMachineOffersToEject() async throws {
        let running = try Running("ports")
        running.answers["helper"] = "helper off"
        running.answers["usb-stick"] = "no USB port is free"
        await running.deliver([try running.keep.file("fourth.txt")])
        #expect(running.keep.library.problem
            == "There is no room for another USB stick. Eject the ones in the machine first. Ejecting inside the machine is not enough.")
        #expect(running.keep.library.problemEject == running.machine.id)
        #expect(running.keep.library.canEjectSticks(running.machine.id))
        // The offer goes with the message it was made with.
        running.keep.library.problem = "Something else."
        #expect(running.keep.library.problemEject == nil)
    }

    @Test func aWindowsMachineIsNotToldOfLinuxDesktops() {
        #expect(Library.stickNotice(["/tmp/a.txt"], system: .windows) == "Put “a.txt” on a USB stick named NOTVM in the machine")
    }

    @Test func aComplaintAboutAFileReadsAsASentence() {
        let said = Library.complaint("cannot make the stick: /Users/someone/Desktop/locked.txt: Permission denied (os error 13)",
                                     home: "/Users/someone")
        #expect(said == "Cannot make the stick: ~/Desktop/locked.txt: Permission denied.")
    }

    @Test func withSticksOffOnlyTheHelperTakesFiles() async throws {
        let running = try Running("off")
        let file = try running.keep.file("kept.txt")
        running.answers["helper"] = "helper quiet"
        await running.deliver([file], sticks: false)
        #expect(running.asked.last == "send \(file.path)")
        #expect(running.said("Waiting for the helper script in “\(running.machine.name)” to run."))
        running.answers["helper"] = "helper off"
        await running.deliver([file], sticks: false)
        #expect(running.asked.last == "helper")
        #expect(running.keep.library.problem?.hasPrefix("Turn on") == true)
    }

    @Test func aRefusalIsShownAndNothingIsSaidToHaveGone() async throws {
        let running = try Running("full")
        let file = try running.keep.file("refused.txt")
        running.answers["helper"] = "helper off"
        running.answers["usb-stick"] = "the Mac has 1 MiB free where the stick is made"
        await running.deliver([file])
        #expect(running.keep.library.problem == "The Mac has 1 MiB free where the stick is made.")
        #expect(!Notices.shared.items.contains { $0.text.contains("refused.txt") })
        #expect(running.keep.library.working.isEmpty)
    }

    @Test func aPausedMachineIsAskedNothing() async throws {
        let running = try Running("paused", paused: true)
        await running.deliver([try running.keep.file("one.txt")])
        #expect(running.asked.isEmpty)
        #expect(running.keep.library.problem == "Resume the machine, then send the files again.")
    }

    @Test func aLinkIsNoFileAndIsNotSpokenOfAsOne() async throws {
        let running = try Running("link")
        let link = try #require(URL(string: "https://example.com/a"))
        await running.deliver([link])
        #expect(running.asked.isEmpty)
        #expect(running.keep.library.problem == nil)
        // Beside a file, it is not counted among the names that cannot be sent.
        await running.deliver([link, try running.keep.file("one.txt")])
        #expect(running.asked.count == 2)
        #expect(!Notices.shared.items.contains { $0.text.hasPrefix("Left out") })
    }

    @Test func moreThanOneRequestHoldsIsRefused() async throws {
        let running = try Running("many")
        running.answers["helper"] = "helper off"
        let long = String(repeating: "n", count: 200)
        await running.deliver((0..<400).map { URL(fileURLWithPath: "/tmp/\(long)\($0)") })
        #expect(running.asked == ["helper"])
        #expect(running.keep.library.problem?.hasPrefix("That is too many files") == true)
    }
}

/// The outline over a page that files are dragged on, in light and dark. Drawn only when NOTVM_DROP_SNAPSHOTS names a
/// folder. Drawn in the process, so the glass of its label may be missing.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_DROP_SNAPSHOTS"]?.isEmpty == false))
func dropPictures() async throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_DROP_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let keep = try Keep("drop")
    let machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    try keep.add(machine)
    // A second machine of the same name, so that the warning under the name field is in the picture too.
    try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("b.img").path))
    keep.library.stillLife = true
    for (scheme, mode) in [(ColorScheme.light, "light"), (.dark, "dark")] {
        let view = MachineView(machine: machine)
            .overlay { DropHighlight(words: "Drop to send to “\(machine.name)”") }
            .environment(keep.library)
            .frame(width: 700, height: 700, alignment: .top)
            .background(Color(nsColor: .windowBackgroundColor))
        let host = NSHostingView(rootView: view)
        host.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 700, height: 700),
                              styleMask: .borderless, backing: .buffered, defer: false)
        window.appearance = host.appearance
        window.contentView = host
        try await Task.sleep(for: .milliseconds(600))
        let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        try #require(picture.representation(using: .png, properties: [:]))
            .write(to: out.appendingPathComponent("drop-\(mode).png"))
    }
}

@MainActor @Test func aMacMachineFoundRunningIsNotOfferedEjectUSBSticks() throws {
    let keep = try Keep("mac-sticks")
    let mac = try keep.add(Machine(name: "Mac", system: .macos, disk: try keep.file("mac.img").path))
    let linux = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    keep.library.apply(Dictionary(uniqueKeysWithValues: try [mac, linux].map {
        ($0.id, try #require(Control.Status("running 4242 \($0.disk)")))
    }))
    keep.library.noteRunningAtLaunch()
    #expect(!keep.library.canEjectSticks(mac.id))
    #expect(keep.library.canEjectSticks(linux.id))
}
