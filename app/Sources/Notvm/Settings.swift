import SwiftUI

/// The names under which the app keeps its own settings.
enum Settings {
    static let menuBar = "showInMenuBar"
    static let keepAwake = "keepAwake"
}

struct SettingsView: View {
    @AppStorage(Settings.menuBar) private var menuBar = true
    @AppStorage(Settings.keepAwake) private var keepAwake = false

    var body: some View {
        Form {
            Toggle("Show running machines in the menu bar", isOn: $menuBar)
            Toggle("Keep the Mac awake while a machine runs", isOn: $keepAwake)
        }
        .formStyle(.grouped)
        .frame(width: 440)
        .fixedSize(horizontal: false, vertical: true)
    }
}
