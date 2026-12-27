import SwiftUI

/// What Pause All and Resume All are about.
extension Library {
    /// The running machines that can be held from here: not macOS ones, which have no controls, nor one that is being
    /// suspended or has been.
    private var pausable: [Machine] {
        machines.filter { running.contains($0.id) && $0.hasControls && !suspending.contains($0.id) && !wasSaved($0.id) }
    }

    var canPauseAll: Bool { !pausable.isEmpty }

    /// Whether every one of them is paused already, when what is offered is Resume All.
    var allPaused: Bool { canPauseAll && pausable.allSatisfy { statuses[$0.id]?.paused == true } }

    /// Pause each one that is going on, or let each paused one go on. The direction is the caller's, so that what is
    /// done is what was read, also when a machine has changed since. One that refuses says so, and the rest are asked
    /// all the same.
    func setAllPaused(_ paused: Bool) async {
        for machine in pausable where (statuses[machine.id]?.paused == true) != paused {
            // One may have stopped, or been taken up to be suspended, while those before it were asked.
            guard pausable.contains(where: { $0.id == machine.id }) else { continue }
            _ = await ask(paused ? "pause" : "resume", of: machine.id)
        }
        refresh()
    }
}

/// Pause All, or Resume All once all of them are paused: the menu's item, by itself.
struct PauseAllButton: View {
    let library: Library

    var body: some View {
        let resume = library.allPaused
        Button(resume ? "Resume All" : "Pause All") { Task { await library.setAllPaused(!resume) } }
            .help(resume ? "Let every paused machine go on" : "Hold every running machine where it is")
            .disabled(library.running.count < 2 || !library.canPauseAll || library.suspendingAllAt != nil)
    }
}

extension PaletteCommand {
    /// The same in the command palette, while more than one machine runs.
    @MainActor static func pauseAll(in library: Library) -> [PaletteCommand] {
        guard library.canPauseAll else { return [] }
        let resume = library.allPaused
        let title = resume ? String(localized: "Resume All") : String(localized: "Pause All")
        return [PaletteCommand(id: "pause-all", title: title, symbol: resume ? "play.circle" : "pause.circle") {
            Task { await library.setAllPaused(!resume) }
        }]
    }
}
