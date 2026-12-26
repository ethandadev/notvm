import AppKit
import SwiftUI
import Synchronization
import Testing

@testable import Notvm

/// What the main window puts up when asked: the New Machine sheet and the questions.
private struct Asking: View {
    @Environment(Library.self) private var library
    var body: some View {
        @Bindable var library = library
        Color.clear
            .sheet(isPresented: $library.creating) { NewMachineView { library.page = .machine($0) } }
            .modifier(Warnings())
    }
}

/// Type into the field whose prompt begins `prompt`, over what it holds. The keyboard is given to it directly: a click
/// into a text field would not come back.
@MainActor
private func type(_ words: String, into window: NSWindow, prompted prompt: String = "") async throws {
    func field() -> NSTextField? {
        window.views(NSTextField.self).first { $0.isEditable && ($0.placeholderString ?? "").hasPrefix(prompt) }
    }
    try await until("a field to type in") { field() != nil }
    window.makeFirstResponder(field())
    let editor = try #require(field()?.currentEditor() as? NSTextView)
    editor.insertText(words, replacementRange: NSRange(location: 0, length: editor.string.utf16.count))
}

/// The New Machine sheet of `window`, once it is up.
@MainActor
private func form(_ library: Library, over window: NSWindow) async throws -> NSWindow {
    library.creating = true
    try await until("the New Machine sheet") { window.attachedSheet?.element("Create") != nil }
    return try #require(window.attachedSheet)
}

/// Buttons pressed as a person presses them, one test at a time.
@Suite(.serialized) @MainActor
struct PressTests {
    @Test func newMachineIsMadeByCreateAndNotByCancel() async throws {
        let keep = try Keep("press-new")
        keep.library.stillLife = true
        let window = FrontWindow(Asking().environment(keep.library), width: 700, height: 700)
        defer { window.dismiss() }

        var sheet = try await form(keep.library, over: window)
        try await type("", into: sheet)
        try await until("Create to be off without a name") { sheet.element("Create")?.enabled == false }
        try await sheet.press("Cancel") { window.attachedSheet == nil }
        #expect(keep.library.machines.isEmpty)
        #expect(keep.inDisks.isEmpty)

        sheet = try await form(keep.library, over: window)
        try await type("  Pressed One  ", into: sheet)
        try await until("Create to be on") { sheet.element("Create")?.enabled == true }
        try await sheet.press("Create") { window.attachedSheet == nil }
        #expect(keep.library.machines.map(\.name) == ["Pressed One"])
        #expect(keep.inDisks.count == 1)
    }

    @Test func removingAsksAndDoesWhatIsAnswered() async throws {
        let keep = try Keep("press-remove")
        keep.library.stillLife = true
        var trashed: [String] = []
        keep.library.moveToTrash = {
            trashed.append($0.lastPathComponent)
            try FileManager.default.removeItem(at: $0)
        }
        // A name of its own, as the notices of every test are in one list.
        let name = "Pressed \(UUID().uuidString.prefix(8))"
        let machine = try keep.add(Machine(name: name, system: .linux,
                                           disk: try keep.file("a.img", in: keep.disks).path))
        let window = FrontWindow(Asking().environment(keep.library), width: 700, height: 700)
        defer { window.dismiss() }

        keep.library.removing = machine
        try await window.answer("Cancel")
        #expect(keep.listed(machine) != nil)

        keep.library.removing = machine
        try await window.answer("Remove and Keep Disk")
        try await until("the machine to leave the list") { keep.listed(machine) == nil }
        #expect(FileManager.default.fileExists(atPath: machine.disk) && trashed.isEmpty)

        let notice = try #require(Notices.shared.items.first { $0.text.contains(name) })
        let row = FrontWindow(NoticeRow(notice: notice).environment(keep.library), width: 600, height: 100)
        defer { row.dismiss() }
        try await row.press("Undo") { keep.listed(machine) != nil }

        keep.library.removing = machine
        try await window.answer("Remove and Move Disk to Trash")
        try await until("the machine to leave the list") { keep.listed(machine) == nil }
        // What goes with the disk is offered to the Trash after it, whether there is any or not.
        try await until("the disk to reach the Trash") { trashed.first == "a.img" }
        #expect(!FileManager.default.fileExists(atPath: machine.disk))
    }

    @Test func snapshotsAreTakenRestoredAndDeletedByTheirButtons() async throws {
        let keep = try Keep("press-snapshots")
        keep.library.schedulesItself = false
        // Stands in for `notvm snapshot <disk> <verb> [name]`.
        let tool = try keep.file("notvm", """
            #!/bin/sh
            [ "$1" = snapshot ] && [ -n "$2" ] || exit 0
            mkdir -p "$2.snapshots"
            case "$3" in
                list) ls "$2.snapshots" ;;
                save) cp "$2" "$2.snapshots/$4" ;;
                restore) cp "$2.snapshots/$4" "$2" ;;
                delete) rm "$2.snapshots/$4" ;;
            esac
            """)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        keep.library.binaryOverride = tool
        let disk = try keep.file("s.img", "first", in: keep.disks)
        let machine = try keep.add(Machine(name: "Debian", system: .linux, disk: disk.path))
        defer { UserDefaults.standard.removeObject(forKey: SnapshotOrder.restoredKey(machine.id)) }
        let suite = "notvm.tests.press.\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { store.removePersistentDomain(forName: suite) }
        MachineTab.show(.snapshots, for: machine.id, in: store)
        let view = MachineView(machine: machine).environment(keep.library).defaultAppStorage(store)
        let window = FrontWindow(view, width: 700, height: 1800)
        defer { window.dismiss() }
        func kept() -> Bool { keep.library.snapshots[machine.id]?.contains("mine") == true }
        func idle() -> Bool { keep.library.activity[machine.id] == nil }

        // A click before the list is read starts nothing to be seen, and a second one would find the name field empty.
        try await until("the list of snapshots") { keep.library.snapshots[machine.id] != nil }
        try await type("mine", into: window, prompted: "Optional name")
        try await window.press("Take Snapshot") { !idle() || kept() }
        try await until("the snapshot to be taken") { kept() && idle() }

        try keep.file("s.img", "second", in: keep.disks)
        try await window.press("Restore mine") { window.attachedSheet != nil }
        try await window.answer("Cancel")
        #expect(keep.read(disk.path) == "second")
        try await window.press("Restore mine") { window.attachedSheet != nil }
        try await window.answer("Restore")
        try await until("the disk to go back") { keep.read(disk.path) == "first" && idle() }

        // Delete is in the row's menu, which SwiftUI fills only as it opens on the screen: the page is asked instead.
        window.dismiss()
        keep.library.asked = .delete("mine")
        for answer in ["Cancel", "Delete"] {
            let page = FrontWindow(view, width: 700, height: 1800)
            defer { page.dismiss() }
            #expect(kept())
            try await page.answer(answer)
            if answer == "Cancel" { #expect(kept()) }
        }
        try await until("the snapshot to go") { !kept() && idle() }
    }

    @Test func theSwitchesOfSettingsKeepWhatIsChosen() async throws {
        let keep = try Keep("press-settings")
        keep.library.stillLife = true
        // Settings of the test's own, so that no other test finds them changed.
        let suite = "notvm.tests.press.\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { store.removePersistentDomain(forName: suite) }
        store.set(SettingsView.Pane.general.rawValue, forKey: Settings.pane)
        let view = SettingsView().environment(keep.library).defaultAppStorage(store)
        let window = FrontWindow(view, width: 520, height: 900)
        defer { window.dismiss() }

        // A switch says nothing of itself: it is the one level with its words.
        func box(_ label: String) -> Element? {
            guard let words = window.element(label, role: "AXStaticText") else { return nil }
            return window.elements.filter { $0.role == "AXCheckBox" }
                .min { abs($0.frame.midY - words.frame.midY) < abs($1.frame.midY - words.frame.midY) }
        }
        for (label, key, usual) in [("Allow links to control machines", Settings.allowLinks, false),
                                    ("Ease machines off when the Mac is hot or in Low Power Mode", Settings.easeOff, true)] {
            func chosen() -> Bool { store.object(forKey: key) as? Bool ?? usual }
            for wanted in [!usual, usual] {
                try await window.click(label, { box(label) }) { chosen() == wanted }
            }
        }
    }

    @Test func checkNowLooksForAnUpdate() async throws {
        let looked = Mutex(0)
        let suite = "notvm.tests.press.\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { store.removePersistentDomain(forName: suite) }
        struct No: Error {}
        let services = Updater.Services(
            latest: { looked.withLock { $0 += 1 }; return nil },
            refusal: { nil }, download: { _, _, _ in throw No() }, stage: { _, _, _ in throw No() },
            install: { _ in throw No() }, processes: { 0 }, relaunch: {})
        let updater = Updater(services: services, store: store, current: AppVersion("1.0.0"))
        let view = Form { Section { UpdateSettingsRows(updater: updater) } }.formStyle(.grouped)
        let window = FrontWindow(view, width: 480, height: 220)
        defer { window.dismiss() }
        try await window.press("Check Now") { looked.withLock { $0 } > 0 }
    }
}
