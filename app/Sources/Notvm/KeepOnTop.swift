import SwiftUI

/// Keep on Top: the menu's item for a machine's own window, by itself. Not there yet.
struct KeepOnTopButton: View {
    let library: Library
    let machine: Machine?

    var body: some View { EmptyView() }
}

extension PaletteCommand {
    /// The same in the command palette, for a running machine.
    @MainActor static func keepOnTop(_ machine: Machine, in library: Library) -> [PaletteCommand] { [] }
}

extension Library {
    /// A machine was found running, in the process `pid`, or runs on in another than before, as after a reset.
    func noteWindow(of id: UUID, pid: Int32) {}

    /// The machine has stopped.
    func forgetWindow(of id: UUID) {}
}
