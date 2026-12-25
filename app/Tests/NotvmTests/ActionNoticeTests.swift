import AppKit
import Testing

@testable import Notvm

/// A running machine whose control socket answers `answer` to everything, and what it was asked.
@MainActor
private final class Answering {
    let keep: Keep
    let machine: Machine
    var answer: String? = "ok"
    private(set) var asked: [String] = []

    init(_ name: String) throws {
        keep = try Keep(name)
        let machine = Machine(name: "Debian \(name)", system: .linux, disk: try keep.file("a.img").path)
        try keep.add(machine)
        self.machine = machine
        keep.library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
        keep.library.control = { [weak self] _, request, _ in
            self?.asked.append(request)
            return self?.answer
        }
    }

    /// Wait for `count` requests to have been made and answered.
    func settle(_ count: Int = 1) async throws {
        for _ in 0..<200 where asked.count < count { try await Task.sleep(for: .milliseconds(5)) }
        try await Task.sleep(for: .milliseconds(20))
    }
}

@MainActor
private func said(_ text: String) -> Bool { Notices.shared.items.contains { $0.text == text } }

/// Serialized, since each looks for its own words among the few notices the window keeps.
@MainActor @Suite(.serialized) struct ActionNoticeTests {
    @Test func whatIsSentToAMachineIsSaidOnlyOnceItIsTaken() async throws {
        let running = try Answering("keys")
        let clipboard = NSPasteboard.withUniqueName()
        defer { clipboard.releaseGlobally() }
        clipboard.setString("seven!!", forType: .string)

        running.answer = "this machine has no USB keyboard"
        running.keep.library.sendControlAltDelete(running.machine.id)
        running.keep.library.typeClipboard(into: running.machine.id, from: clipboard)
        try await running.settle(2)
        #expect(!said("Sent Control-Alt-Delete"))
        #expect(!said("Typing 7 characters into the machine"))
        #expect(running.keep.library.problem != nil)

        running.answer = "ok"
        running.keep.library.sendControlAltDelete(running.machine.id)
        running.keep.library.typeClipboard(into: running.machine.id, from: clipboard)
        try await running.settle(4)
        #expect(running.asked.suffix(2).sorted() == ["key ctrl+alt+delete", "type seven!!"])
        #expect(said("Sent Control-Alt-Delete"))
        #expect(said("Typing 7 characters into the machine"))
    }

    @Test func copyingTheSSHCommandSaysSo() throws {
        let keep = try Keep("ssh")
        var machine = Machine(name: "Debian", system: .linux, disk: "a.img")
        machine.advanced.forward = "2222:22"
        let clipboard = NSPasteboard.withUniqueName()
        defer { clipboard.releaseGlobally() }
        keep.library.copySSHCommand(of: machine, port: 2299, to: clipboard)
        #expect(clipboard.string(forType: .string) == machine.sshCommand(port: 2299))
        #expect(said("ssh command copied"))
    }

    @Test func aSnapshotFromTheMenuBarWithNoWindowIsANotification() async throws {
        let keep = try Keep("away")
        let tool = try keep.file("notvm", """
            #!/bin/sh
            if [ "$3" = list ]; then cat "$2.names" 2>/dev/null; exit 0; fi
            if [ "$3" = save ]; then echo "$4" >> "$2.names"; fi
            """)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        keep.library.binaryOverride = tool
        let machine = try keep.add(Machine(name: "Away \(UUID().uuidString.prefix(6))", system: .linux,
                                           disk: try keep.file("a.img").path))
        var posted: [(String, String, String)] = []
        keep.library.notify = { posted.append(($0, $1, $2)) }
        let text = "Snapshot taken of “\(machine.name)”"

        keep.library.mainWindowShown = { false }
        await keep.library.takeSnapshotAnnounced(of: machine, fromMenuBar: true)
        #expect(posted.map(\.1) == [text])
        #expect(posted.first?.2 == "\(machine.id.uuidString).snapshot")
        #expect(!said(text))

        // With the window in view, and from anywhere else, it is said in the window.
        keep.library.mainWindowShown = { true }
        await keep.library.takeSnapshotAnnounced(of: machine, named: "second", fromMenuBar: true)
        keep.library.mainWindowShown = { false }
        await keep.library.takeSnapshotAnnounced(of: machine, named: "third")
        #expect(posted.count == 1)
        #expect(Notices.shared.items.filter { $0.text == text }.count == 2)
    }
}

@MainActor @Test func copyingTheCommandLineSaysSo() throws {
    let keep = try Keep("command")
    let machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    try keep.add(machine)
    let clipboard = NSPasteboard.withUniqueName()
    defer { clipboard.releaseGlobally() }
    keep.library.copyCommandLine(machine, to: clipboard)
    #expect(keep.library.problem == nil)
    #expect(clipboard.string(forType: .string) == keep.library.commandLine(machine))
    #expect(Notices.shared.items.contains { $0.text == "Command copied" })
}

@MainActor @Test func aThingUnderWayKeepsItsNameWhenAnEarlierOneFinishes() {
    let both = WorkingNotes.keyed(["Copying", "Exporting", "Copying"])
    #expect(Set(both).count == 3)
    #expect(WorkingNotes.keyed(["Exporting", "Copying"]).allSatisfy(both.contains))
}
