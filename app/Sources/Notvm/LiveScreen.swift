import SwiftUI
import VisionKit

/// Live Screen: the picture in a machine's own window is frozen, and its text, links and objects can be taken from it.
/// The window does it itself (app/Sources/NotvmLive); the app only brings it to the front and asks.
struct LiveScreenButton: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        let why = machine.flatMap(library.whyNoLiveScreen)
        let ready = machine.map { library.running.contains($0.id) && $0.hasControls } ?? false && why == nil
        Button("Freeze Live Screen", systemImage: "hand.point.up.left.and.text") {
            if let machine { library.freezeScreen(of: machine.id) }
        }
        .help(why ?? String(localized: "Freeze the picture in the machine’s window to select text and click links in it. The machine keeps running. Control-Option-L does the same there."))
        .disabled(!ready)
    }
}

extension Shortcut {
    /// What freezes the picture in a machine's window. It cannot be changed, so nothing else is let have it.
    static let liveScreen = Shortcut(text: "ctrl+option+l")
}

extension PaletteCommand {
    /// The same in the command palette, for a running machine.
    @MainActor static func liveScreen(of machine: Machine, in library: Library) -> [PaletteCommand] {
        guard library.whyNoLiveScreen(machine) == nil else { return [] }
        return [PaletteCommand(id: "live \(machine.id)", title: String(localized: "Freeze Live Screen of \(machine.name)"),
                               symbol: "hand.point.up.left.and.text", tags: machine.tags ?? []) { library.freezeScreen(of: machine.id) }]
    }
}

extension Library {
    /// Whether this Mac can read pictures, which does not change while the app runs.
    static let macHasLiveScreen = ImageAnalyzer.isSupported

    /// Why there is no Live Screen for the machine, as far as is known without freezing anything.
    func whyNoLiveScreen(_ machine: Machine) -> String? {
        if !Self.macHasLiveScreen { return String(localized: "This Mac cannot read text in pictures.") }
        if withoutLiveScreen.contains(machine.id) {
            return String(localized: "This machine was started by an older version of notvm. Shut it down and start it again.")
        }
        return nil
    }

    /// A machine was found running, or runs on in another process: ask it once whether it has Live Screen. One that
    /// is slow to answer is not taken for one that has none.
    @discardableResult
    func noteLiveScreen(of id: UUID) -> Task<Void, Never>? {
        withoutLiveScreen.remove(id)
        guard let machine = machines.first(where: { $0.id == id }), machine.hasControls else { return nil }
        return Task {
            let answer = await control(machine.disk, "live-screen", 2000)
            if answer == "unknown request" || answer == "live-screen no" { withoutLiveScreen.insert(id) }
        }
    }

    /// Bring the machine's window to the front and freeze its picture.
    @discardableResult
    func freezeScreen(of id: UUID) -> Task<Void, Never> {
        Task {
            showWindow(of: id)
            _ = await ask("live-screen on", of: id)
        }
    }
}
