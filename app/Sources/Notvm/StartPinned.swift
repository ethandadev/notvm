import SwiftUI

/// Start Pinned: every pinned machine that is off is started, and every suspended one resumed.
extension Library {
    var pinnedToStart: [Machine] {
        pinnedMachines.filter { !running.contains($0.id) && !busy.contains($0.id) && $0.template != true }
    }

    var canStartPinned: Bool { !pinnedToStart.isEmpty && suspendingAllAt == nil }

    /// One after another, as Start does each. One that cannot be started does not stop the rest, and each that could not
    /// is said, not only the last.
    func startPinned() {
        var refused: [String] = []
        for machine in pinnedToStart {
            let before = problemsRaised
            if !start(machine), problemsRaised > before, let problem {
                refused.append(String(localized: "“\(machine.name)”: \(problem)"))
            }
        }
        if refused.count > 1 {
            alert(String(localized: "Not every pinned machine was started"), refused.joined(separator: "\n"))
        }
    }
}

/// The menus' item.
struct StartPinnedButton: View {
    let library: Library

    var body: some View {
        Button("Start Pinned") { library.startPinned() }
            .help("Start or resume every pinned machine")
            .disabled(!library.canStartPinned)
    }
}

extension PaletteCommand {
    @MainActor static func startPinned(in library: Library) -> [PaletteCommand] {
        guard library.canStartPinned else { return [] }
        return [PaletteCommand(id: "start-pinned", title: String(localized: "Start Pinned"), symbol: "pin") {
            library.startPinned()
        }]
    }
}
