import AppKit
import Observation
import SwiftUI

/// What the Mac's clipboard holds, as far as the menus need to know. Only its kinds are looked at, never what is in it,
/// and only when a menu that shows one of the entries is opened, or the command palette: it is not watched.
@MainActor
@Observable
final class ClipboardState {
    static let shared = ClipboardState()

    /// True until a menu has been opened, so that nothing is grey that has not been looked at.
    private(set) var hasSendable = true
    private(set) var hasSettings = true

    /// The clipboard looked at. A test process has one of its own, so that no test reads the person's.
    @ObservationIgnored var pasteboard: () -> NSPasteboard = {
        TestRun.isOne ? NSPasteboard(name: .init("dev.ethanda.notvm.tests")) : .general
    }

    private init() {
        NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: nil,
                                               queue: nil) { [weak self] note in
            // Menus are tracked on the main thread.
            MainActor.assumeIsolated {
                guard let self, let menu = note.object as? NSMenu,
                      menu === NSApp?.mainMenu || Self.shows(menu) else { return }
                self.look()
            }
        }
    }

    /// Whether `menu`, or a submenu of it, has one of the entries that go by the clipboard.
    static func shows(_ menu: NSMenu) -> Bool {
        let titles = [String(localized: "Send What You Copied"), String(localized: "Paste Settings…")]
        return menu.items.contains { titles.contains($0.title) || $0.submenu.map(shows) == true }
    }

    func look() {
        let pasteboard = pasteboard()
        hasSendable = Self.sendable(pasteboard)
        hasSettings = pasteboard.types?.contains(CopiedSettings.type) == true
    }

    /// Whether it holds files of the Mac or a picture. Text alone is for Type Clipboard into Machine.
    static func sendable(_ pasteboard: NSPasteboard) -> Bool {
        pasteboard.canReadObject(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true])
            || pasteboard.types?.contains { $0 == .png || $0 == .tiff } == true
    }
}

extension Library {
    /// Where copied pictures lie while a machine may still have to fetch them.
    var copiedPictures: URL { folder.appendingPathComponent("Clipboard") }

    /// Throw away the copied pictures of one machine, or of every machine but `keeping`.
    func discardCopiedPictures(of id: UUID) {
        try? FileManager.default.removeItem(at: copiedPictures.appendingPathComponent(id.uuidString))
    }

    func discardCopiedPictures(keeping: Set<UUID>) {
        let kept = Set(keeping.map(\.uuidString))
        let found = (try? FileManager.default.contentsOfDirectory(atPath: copiedPictures.path)) ?? []
        for name in found where !kept.contains(name) {
            try? FileManager.default.removeItem(at: copiedPictures.appendingPathComponent(name))
        }
    }

    nonisolated static func copiedPictureName(at date: Date = .now) -> String {
        let stamp = DateFormatter()
        stamp.locale = Locale(identifier: "en_US_POSIX")
        stamp.dateFormat = "yyyy-MM-dd HH.mm.ss"
        return String(localized: "Picture \(stamp.string(from: date))") + ".png"
    }

    /// The clipboard's picture as a PNG.
    static func copiedPNG(_ pasteboard: NSPasteboard) -> Data? {
        if let png = pasteboard.data(forType: .png) { return png }
        return pasteboard.data(forType: .tiff).flatMap(NSBitmapImageRep.init(data:))?
            .representation(using: .png, properties: [:])
    }

    /// Send the files or the picture on the clipboard into a running machine, as Send Files… does.
    @discardableResult
    func sendCopied(to id: UUID, from pasteboard: NSPasteboard? = nil, sticks: Bool = Library.sticksForFiles,
                    ask: ((String, String, Int32) async -> String?)? = nil) -> Task<Void, Never>? {
        guard let machine = machines.first(where: { $0.id == id }), machine.hasControls, running.contains(id),
              statuses[id]?.paused != true, !suspending.contains(id) else { return nil }
        let pasteboard = pasteboard ?? ClipboardState.shared.pasteboard()
        let ask = ask ?? control
        let files = pasteboard.readObjects(forClasses: [NSURL.self],
                                           options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
        if !files.isEmpty {
            return Task { await deliver(files, to: id, sticks: sticks, ask: ask) }
        }
        guard let png = Self.copiedPNG(pasteboard) else {
            Notices.shared.post(String(localized: "There is no picture or file on the clipboard"), symbol: "clipboard")
            return nil
        }
        let place = copiedPictures.appendingPathComponent(id.uuidString).appendingPathComponent(UUID().uuidString)
        let file = place.appendingPathComponent(Self.copiedPictureName())
        do {
            try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true,
                                                    attributes: [.posixPermissions: 0o700])
            try png.write(to: file)
        } catch {
            alert(String(localized: "“\(machine.name)” cannot take files"), error.localizedDescription)
            return nil
        }
        return Task {
            // The helper only takes note of the path and fetches the file later, so that one stays until the machine
            // stops. A stick holds a copy once the machine has answered, and a picture that was refused is not wanted.
            var wanted = false
            await deliver([file], to: id, sticks: sticks) { disk, request, wait in
                let answer = await ask(disk, request, wait)
                if request.hasPrefix("send ") ? answer == "ok" : request.hasPrefix("usb-stick ro ") && answer == nil {
                    wanted = true
                }
                return answer
            }
            if !wanted { try? FileManager.default.removeItem(at: place) }
        }
    }
}

/// The entry, for the More menu and the Edit menu.
struct SendCopiedButton: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        let ready = machine.map {
            library.running.contains($0.id) && $0.hasControls && library.statuses[$0.id]?.paused != true
                && !library.suspending.contains($0.id)
        } ?? false
        Button("Send What You Copied", systemImage: "clipboard") { if let machine { library.sendCopied(to: machine.id) } }
            .help("Send the picture or the files on the clipboard into the machine")
            .disabled(!ready || !ClipboardState.shared.hasSendable)
    }
}

/// What the Edit menu has for a machine, under Paste.
struct CarryCommands: Commands {
    let library: Library

    var body: some Commands {
        CommandGroup(after: .pasteboard) {
            Divider()
            SendCopiedButton(library: library, machine: library.commandTarget)
            SettingsCopyButtons(library: library, machine: library.commandTarget)
        }
    }
}

extension PaletteCommand {
    /// The same in the command palette, for a machine that is going on: listed only when there is something to send.
    @MainActor static func sendCopied(to machine: Machine, in library: Library) -> [PaletteCommand] {
        guard ClipboardState.shared.hasSendable else { return [] }
        return [PaletteCommand(id: "send-copied \(machine.id)",
                               title: String(localized: "Send What You Copied to \(machine.name)"), symbol: "clipboard",
                               tags: machine.tags ?? []) { library.sendCopied(to: machine.id) }]
    }
}
