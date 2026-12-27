import SwiftUI

/// Copy Screenshot in 5 Seconds: the menu's item, by itself. Not there yet.
struct TimedScreenshotButton: View {
    let library: Library
    let machine: Machine?

    var body: some View { EmptyView() }
}

extension PaletteCommand {
    /// The same in the command palette, for a running machine.
    @MainActor static func timedScreenshot(of machine: Machine, in library: Library) -> [PaletteCommand] { [] }
}
