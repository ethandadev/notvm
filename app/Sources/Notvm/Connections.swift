import Observation
import SwiftUI

/// Whether the toolbar's popover of the Mac's Wi-Fi and Bluetooth is open, so that the palette and a machine's page can open it.
@MainActor
@Observable
final class Connections {
    var shown = false
}

/// The Mac's Wi-Fi and Bluetooth, side by side in the popover of the toolbar. They are the Mac's, not a machine's.
struct ConnectionsView: View {
    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                WiFiView(compact: true)
                BluetoothView(compact: true)
            }
        }
        .frame(width: 440, height: 580)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Wi-Fi and Bluetooth of this Mac")
    }
}
