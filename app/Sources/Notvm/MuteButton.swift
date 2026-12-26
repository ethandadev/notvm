import SwiftUI

/// Turns a running machine's sound off, and on again. Nothing for a machine that does not say whether it is muted.
struct MuteButton: View {
    let library: Library
    let machine: UUID

    var body: some View {
        if let muted = library.statuses[machine]?.muted {
            Button(muted ? "Unmute" : "Mute", systemImage: muted ? "speaker.wave.2" : "speaker.slash") {
                Task { if await library.ask(muted ? "mute off" : "mute on", of: machine) { library.refresh() } }
            }
            .help(muted ? "Hear the machine again" : "Silence the machine, without changing its own volume")
        }
    }
}
