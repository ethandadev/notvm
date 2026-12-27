import AppKit
import SwiftUI
import Testing

@testable import Notvm

@MainActor
@Suite(.serialized)
struct CopySettingsTests {
    /// Two stopped machines in a library of their own, and a clipboard of their own.
    @MainActor final class Two {
        let keep: Keep
        let from: Machine
        let onto: Machine
        let pasteboard = NSPasteboard.withUniqueName()

        init(_ name: String, system: Machine.System = .linux, set: (inout Machine) -> Void = { _ in }) throws {
            keep = try Keep(name)
            keep.library.stillLife = true
            var from = Machine(name: "Source", system: .linux, disk: try keep.file("a.img").path)
            (from.cpus, from.memoryGB, from.width, from.height) = (2, 4, 2560, 1440)
            from.microphone = true
            set(&from)
            self.from = try keep.add(from)
            var onto = Machine(name: "Target", system: system, disk: try keep.file("b.img").path)
            (onto.cpus, onto.memoryGB) = (1, 4)
            self.onto = try keep.add(onto)
        }

        deinit { pasteboard.releaseGlobally() }

        var target: Machine { keep.listed(onto)! }
        var library: Library { keep.library }
        func copy() { library.copySettings(of: from.id, to: pasteboard) }
        @discardableResult
        func paste(_ answer: Bool = true) -> String? {
            var asked: String?
            library.pasteSettings(onto: onto.id, from: pasteboard) { alert in
                asked = alert.informativeText
                return answer
            }
            return asked
        }
    }

    @Test func nothingOfTheMachinesIdentityGoesOnTheClipboard() throws {
        let two = try Two("settings-identity") {
            $0.notes = "secret notes"
            $0.tags = ["work"]
            $0.stealth = true
            $0.identity = Identity(model: "ThinkPad T14 Gen 5")
            $0.advanced.forward = "2222:22"
            $0.advanced.mac = "52:54:00:12:34:56"
            $0.installer = "/tmp/installer.iso"
            $0.secondDisk = "/tmp/second.img"
            $0.sshUser = "someone"
            $0.pinned = true
            $0.offline = true
            $0.disposable = true
        }
        two.copy()
        #expect(two.pasteboard.types == [CopiedSettings.type])
        let data = try #require(two.pasteboard.data(forType: CopiedSettings.type))
        let text = String(decoding: data, as: UTF8.self)
        for word in ["secret", "work", "stealth", "ThinkPad", "2222", "52:54", "installer", "second", "someone",
                     "pinned", "offline", "disposable", "Source", "a.img", two.from.id.uuidString] {
            #expect(!text.contains(word), "\(word)")
        }
    }

    @Test func onlyWhatDiffersIsShownAndPastedAndCanBeUndone() throws {
        let two = try Two("settings-paste")
        two.copy()
        let before = two.target
        let asked = try #require(two.paste())
        #expect(asked == """
            Processor cores: 1 → 2
            Resolution: 1920 × 1200 → 2560 × 1440
            Microphone: Off → On
            """)
        #expect(two.target.cpus == 2)
        #expect(two.target.width == 2560)
        #expect(two.target.microphone == true)
        #expect(two.target.name == "Target")
        #expect(two.target.disk == before.disk)
        let notice = try #require(Notices.shared.items.last { $0.text == "Pasted settings onto “Target”" })
        Notices.shared.perform(notice)
        #expect(two.target == before)
    }

    @Test func undoLeavesLaterChangesAlone() throws {
        let two = try Two("settings-undo")
        two.copy()
        two.paste()
        var later = two.target
        later.notes = "written since"
        two.library.update(later)
        Notices.shared.perform(try #require(Notices.shared.items.last { $0.text == "Pasted settings onto “Target”" }))
        #expect(two.target.cpus == 1)
        #expect(two.target.microphone == nil)
        #expect(two.target.notes == "written since")
    }

    @Test func cancelChangesNothing() throws {
        let two = try Two("settings-cancel")
        two.copy()
        two.paste(false)
        #expect(two.target == two.onto)
    }

    @Test func whatTheOtherCannotHaveIsLeftOutAndNamed() throws {
        let two = try Two("settings-windows", system: .windows) {
            $0.acceleration = true
            $0.returnMemory = true
            $0.cpus = 4000
            $0.share = "/no/such/folder/here"
        }
        two.copy()
        let plan = PastePlan(try #require(CopiedSettings.on(two.pasteboard)), onto: two.target)
        #expect(plan.leftOut == ["Processor cores", "Give unused memory back to the Mac", "3D acceleration",
                                 "Shared folder"])
        #expect(!plan.after.acceleration)
        #expect(plan.after.share == nil)
        #expect(plan.after.cpus == 1)
    }

    @Test func aMacMachineGetsOnlyWhatItHas() throws {
        let two = try Two("settings-mac", system: .macos) { $0.helper = true }
        two.copy()
        let plan = PastePlan(try #require(CopiedSettings.on(two.pasteboard)), onto: two.target)
        #expect(plan.changed == ["cpus", "screen", "microphone"])
        #expect(plan.leftOut == ["Share the clipboard and files"])
    }

    @Test func pastingNeverShowsAHiddenMachine() throws {
        let two = try Two("settings-hidden") { $0.acceleration = true }
        var hidden = two.target
        hidden.stealth = true
        two.library.update(hidden)
        two.copy()
        two.paste()
        #expect(two.target.stealth == true)
        #expect(!two.target.acceleration)
        #expect(!two.target.showsGraphicsAdapter)
    }

    @Test func aWrongShortcutOnTheClipboardIsNotTaken() {
        var choices = ImmersiveChoices()
        #expect(CopiedSetting.areShortcuts(choices))
        for wrong in ["a", "ctrl+a", "--help", "ctrl+option+nothing"] {
            choices.shortcuts = ["pause": wrong]
            #expect(!CopiedSetting.areShortcuts(choices), "\(wrong)")
        }
    }

    @Test func aRunningMachineTakesNone() throws {
        let two = try Two("settings-running")
        two.copy()
        two.library.apply([two.onto.id: try #require(Control.Status("running 4242 \(two.onto.disk)"))])
        #expect(!two.library.canPasteSettings(onto: two.target))
        #expect(two.paste() == nil)
        #expect(two.target.cpus == 1)
    }

    @Test func thesameSettingsSaySo() throws {
        let two = try Two("settings-same")
        two.library.copySettings(of: two.onto.id, to: two.pasteboard)
        #expect(two.paste() == nil)
        #expect(Notices.shared.items.contains { $0.text == "“Target” already has these settings" })
    }
}

/// The question before pasting, in light and dark. Drawn only when NOTVM_CARRY_SNAPSHOTS names a folder.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_CARRY_SNAPSHOTS"]?.isEmpty == false))
func pasteSettingsPictures() throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_CARRY_SNAPSHOTS"]!)
    var from = Machine(name: "Debian", system: .linux, disk: "a")
    (from.cpus, from.memoryGB, from.width, from.height) = (4, 8, 2560, 1600)
    (from.microphone, from.helper, from.acceleration) = (true, true, true)
    var onto = Machine(name: "Windows 11", system: .windows, disk: "b")
    (onto.cpus, onto.memoryGB) = (2, 4)
    let plan = PastePlan(CopiedSettings(of: from), onto: onto)
    for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
        NSApplication.shared.appearance = NSAppearance(named: appearance)
        let alert = Library.pasteAlert(plan)
        alert.window.appearance = NSAppearance(named: appearance)
        alert.layout()
        try CarryPictures.write(try #require(alert.window.contentView), appearance,
                                to: out.appendingPathComponent("paste-\(mode).png"))
    }
    NSApplication.shared.appearance = nil
}

/// A view drawn in the process on the window's colour, which an alert's own material is not.
@MainActor
enum CarryPictures {
    static func write(_ view: NSView, _ appearance: NSAppearance.Name, to file: URL) throws {
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        view.appearance = NSAppearance(named: appearance)
        view.layoutSubtreeIfNeeded()
        let picture = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: picture)
        let backed = NSImage(size: view.bounds.size, flipped: false) { bounds in
            view.effectiveAppearance.performAsCurrentDrawingAppearance {
                NSColor.windowBackgroundColor.setFill()
                bounds.fill()
            }
            return picture.draw(in: bounds, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true,
                                hints: nil)
        }
        let flat = try #require(backed.tiffRepresentation.flatMap(NSBitmapImageRep.init(data:)))
        try #require(flat.representation(using: .png, properties: [:])).write(to: file)
    }
}
