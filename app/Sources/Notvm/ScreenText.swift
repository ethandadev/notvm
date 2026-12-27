import SwiftUI

/// Copy Text from the Screen: the menu's item, by itself. Not there yet.
struct CopyTextButton: View {
    let library: Library
    let machine: Machine?

    var body: some View { EmptyView() }
}

extension PaletteCommand {
    /// The same in the command palette, for a running machine that has a screen to read.
    @MainActor static func screenText(of machine: Machine, in library: Library) -> [PaletteCommand] { [] }
}
