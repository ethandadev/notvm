import SwiftUI

/// The names under which the app keeps its own settings.
enum Settings {
    static let menuBar = "showInMenuBar"
    static let keepAwake = "keepAwake"
    static let page = "page"
}

struct SettingsView: View {
    @AppStorage(Settings.menuBar) private var menuBar = true
    @AppStorage(Settings.keepAwake) private var keepAwake = false
    @AppStorage(Settings.notify) private var notify = true

    var body: some View {
        Form {
            Toggle("Show running machines in the menu bar", isOn: $menuBar)
            Toggle("Keep the Mac awake while a machine runs", isOn: $keepAwake)
            Toggle("Tell me when a machine stops", isOn: $notify)
            Button("Show the Welcome Again") { NotificationCenter.default.post(name: .welcome, object: nil) }
            ImmersiveSettings()
        }
        .formStyle(.grouped)
        .frame(width: 440)
        .fixedSize(horizontal: false, vertical: true)
    }
}
