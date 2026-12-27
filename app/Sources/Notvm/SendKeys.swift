import SwiftUI

/// Send Keys: the menu of chords that the Mac would keep for itself. Not there yet.
struct SendKeysMenu: View {
    let library: Library
    let machine: Machine?

    var body: some View { EmptyView() }
}

extension PaletteCommand {
    /// The same in the command palette, for a machine that is going on. Each verb is "keys" and the chord.
    @MainActor static func sendKeys(to machine: Machine, in library: Library) -> [PaletteCommand] { [] }
}
