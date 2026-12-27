import SwiftUI

/// Live Screen: the picture in a machine's own window is frozen, and its text, links and objects can be taken from it.
/// The window does it itself (app/Sources/NotvmLive); the app only brings it to the front and asks.
struct LiveScreenButton: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        let ready = machine.map { library.running.contains($0.id) && $0.hasControls } ?? false
        Button("Freeze Live Screen", systemImage: "hand.point.up.left.and.text") {
            if let machine { library.freezeScreen(of: machine.id) }
        }
        .help("Freeze the picture in the machine’s window to select text and click links in it. The machine keeps running. Control-Option-L does the same there.")
        .disabled(!ready)
    }
}

extension PaletteCommand {
    /// The same in the command palette, for a running machine.
    @MainActor static func liveScreen(of machine: Machine, in library: Library) -> [PaletteCommand] {
        [PaletteCommand(id: "live \(machine.id)", title: String(localized: "Freeze Live Screen of \(machine.name)"),
                        symbol: "hand.point.up.left.and.text", tags: machine.tags ?? []) { library.freezeScreen(of: machine.id) }]
    }
}

extension Library {
    /// Bring the machine's window to the front and freeze its picture. A machine that an older notvm started, and
    /// that has run on since, cannot: that is said, and what helps.
    @discardableResult
    func freezeScreen(of id: UUID) -> Task<Void, Never> {
        Task {
            guard let machine = machines.first(where: { $0.id == id }) else { return }
            showWindow(of: id)
            if await !ask("live-screen on", of: id), problem == Self.sentence("unknown request") {
                alert(String(localized: "“\(machine.name)” does not have Live Screen yet"),
                      String(localized: "It was started by an older version of notvm. Shut it down and start it again."))
            }
        }
    }
}
