import SwiftUI

/// How to get the one installer notvm cannot fetch: Microsoft gives it out only to someone clicking through its page.
struct WindowsGuide: View {
    static var steps: [String] {
        [
            String(localized: "Open Microsoft’s page. Under “Select Download”, pick Windows 11 (multi-edition ISO for Arm64), then press Download Now."),
            String(localized: "Choose your language, press Confirm, then press the download button that appears. The file is several gigabytes."),
            String(localized: "Give notvm the .iso: choose it in the new machine, or drop it on the notvm window."),
            String(localized: "In Windows Setup, enter your product key. With none yet, choose “I don’t have a product key” and activate later in Windows’ Settings."),
        ]
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Getting Windows 11 for ARM").font(.headline)
            ForEach(Array(Self.steps.enumerated()), id: \.offset) { index, step in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text("\(index + 1).").monospacedDigit().foregroundStyle(.secondary)
                    Text(step).fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
            }
            Link("Open Microsoft’s Page", destination: Installer.windowsPage)
                .buttonStyle(.borderedProminent)
        }
        .padding(18)
        .frame(width: 360, alignment: .leading)
    }
}

/// A button that shows the guide beside itself.
struct WindowsGuideButton: View {
    var title: LocalizedStringKey = "How to Get It…"
    @State private var shown = false

    var body: some View {
        Button(title) { shown.toggle() }
            .popover(isPresented: $shown) { WindowsGuide() }
    }
}
