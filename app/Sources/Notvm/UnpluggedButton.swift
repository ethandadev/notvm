import SwiftUI

/// Tells a running machine that its power adapter is out, and in again. Nothing for a machine that does not say it has
/// a battery.
struct UnpluggedButton: View {
    let library: Library
    let machine: UUID

    var body: some View {
        if let unplugged = library.statuses[machine]?.unplugged {
            Button(unplugged ? "Stop Pretending to Be Unplugged" : "Pretend to Be Unplugged",
                   systemImage: unplugged ? "powerplug" : "battery.50percent") {
                Task {
                    if await library.ask(unplugged ? "unplugged off" : "unplugged on", of: machine) { library.refresh() }
                }
            }
            .help(unplugged
                ? "Tell the machine what the Mac’s power really does"
                : "Tell the machine it runs on its battery, whatever the Mac does")
        }
    }
}
