import SwiftUI

/// Pause All, or Resume All once all of them are paused: the menu's item, by itself. Not there yet.
struct PauseAllButton: View {
    let library: Library

    var body: some View { EmptyView() }
}

extension PaletteCommand {
    /// The same in the command palette, while more than one machine runs.
    @MainActor static func pauseAll(in library: Library) -> [PaletteCommand] { [] }
}
