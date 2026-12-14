import AppKit
import SwiftUI
import Testing
import UniformTypeIdentifiers

@testable import Notvm

/// Pictures of the update window in each of its states, of the question about checking by itself, and of the Settings
/// section, in light and dark mode. They are drawn only when NOTVM_SNAPSHOTS names a folder to put them in:
///
///     NOTVM_SNAPSHOTS=/tmp/updates swift test --filter UpdateSnapshots
///
/// With NOTVM_UPDATE_JSON set to GitHub's answer about a release, its notes are drawn too.
@MainActor
@Suite(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_SNAPSHOTS"]?.isEmpty == false))
struct UpdateSnapshots {
    private nonisolated static let notes = """
        ## New
        - Updates: notvm can now check for a newer version and install it, from **Check for Updates…** or once a day.
        - Faster disks, and a fix for sleep on laptops.
          - Only for Linux machines.

        ## Fixed
        - `notvm run` no longer forgets the second disk.

        > Machines made by earlier versions open as before.

        The full list is in the [changelog](https://github.com/ethandadev/notvm).
        """

    private func release(_ notes: String = Self.notes) -> Release {
        Release(version: AppVersion("0.6.0")!, notes: notes, page: UpdateAddresses.releases,
                image: UpdateAddresses.releases, size: 14_394_462, published: Date(timeIntervalSince1970: 1_797_162_572))
    }

    /// The settings section as it looks in the grouped form, which cannot be drawn into a picture.
    private struct SettingsPicture: View {
        let updater: Updater

        private struct Row: ToggleStyle {
            func makeBody(configuration: Configuration) -> some View {
                HStack {
                    configuration.label
                    Spacer()
                    Toggle("", isOn: configuration.$isOn).toggleStyle(StandInSwitchStyle())
                }
            }
        }

        private struct Line: LabeledContentStyle {
            func makeBody(configuration: Configuration) -> some View {
                HStack {
                    configuration.label
                    Spacer()
                    configuration.content
                }
            }
        }

        var body: some View {
            VStack(alignment: .leading, spacing: 8) {
                Text("Updates").font(.headline)
                VStack(alignment: .leading, spacing: 14) { UpdateSettingsRows(updater: updater) }
                    .toggleStyle(Row())
                    .labeledContentStyle(Line())
                    .padding(12)
                    .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 10))
                Text(UpdateSettings.promise)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(20)
            .frame(width: 480)
        }
    }

    @Test func renderTheUpdater() throws {
        let environment = ProcessInfo.processInfo.environment
        let folder = URL(fileURLWithPath: environment["NOTVM_SNAPSHOTS"] ?? "")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // A library of its own, set before any is made, so that the user's machines are never read or touched.
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("snapshots-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let library = Library()
        library.stillLife = true
        let busy = Library()
        busy.stillLife = true
        busy.pose(UUID(), .init(running: true))

        let icon = NSImage(contentsOf: URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().appendingPathComponent("../../../docs/images/icon.png").standardized)
        // Preferences named by a path in the scratch folder, so that none are left among the user's.
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        let store = try #require(UserDefaults(suiteName: scratch.appendingPathComponent("preferences").path))

        // Nothing here asks or changes anything: the network and the disk are stood in for.
        let none = Updater.Services(
            latest: { nil }, refusal: { nil }, download: { _, folder, _ in folder },
            stage: { _, _, _ in throw UpdateError.noApp }, install: { _ in }, processes: { 0 }, relaunch: {})
        func updater(_ phase: Updater.Phase = .idle, having current: String = "0.5.0") -> Updater {
            let updater = Updater(services: none, store: store, current: AppVersion(current))
            updater.pose(phase)
            return updater
        }

        func draw(_ name: String, _ view: some View, library: Library = library) throws {
            for scheme in [ColorScheme.light, .dark] {
                let appearance = try #require(NSAppearance(named: scheme == .dark ? .darkAqua : .aqua))
                var drawn: CGImage?
                appearance.performAsCurrentDrawingAppearance {
                    // The background inside the colour scheme's reach, or it stays light.
                    let renderer = ImageRenderer(content: view
                        .environment(library)
                        .environment(\.stillFrame, true)
                        .background(Color(nsColor: .windowBackgroundColor))
                        .environment(\.colorScheme, scheme))
                    renderer.scale = 2
                    drawn = renderer.cgImage
                }
                let image = try #require(drawn, "\(name) could not be drawn")
                let file = folder.appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light").png")
                let destination = try #require(
                    CGImageDestinationCreateWithURL(file as CFURL, UTType.png.identifier as CFString, 1, nil))
                CGImageDestinationAddImage(destination, image, nil)
                #expect(CGImageDestinationFinalize(destination), "\(file.lastPathComponent) was not written")
            }
        }

        func window(_ name: String, _ phase: Updater.Phase, library: Library = library) throws {
            try draw(name, UpdateWindow(updater: updater(phase), icon: icon), library: library)
        }

        let offer = Updater.Offer(release: release(), refusal: nil)
        try window("update-01-offered", .offered(offer))
        try window("update-02-machine-running", .offered(offer), library: busy)
        try window("update-03-translocated", .offered(.init(release: release(), refusal: .translocated)))
        try window("update-04-not-writable",
                   .offered(.init(release: release(), refusal: .notWritable(folder: "/Applications"))))
        try window("update-05-checking", .checking)
        try window("update-06-downloading", .downloading(offer, 0.45))
        try window("update-07-verifying", .verifying(offer))
        try window("update-08-installed", .installed(release()))
        try window("update-09-up-to-date", .upToDate(AppVersion("0.5.0")!))
        try window("update-10-not-installed",
                   .failed(UpdateError.wrongDeveloper.localizedDescription, offer))
        try window("update-11-not-checked",
                   .failed(UpdateError.offline("The Internet connection appears to be offline.")
                       .localizedDescription, nil))
        if let saved = environment["NOTVM_UPDATE_JSON"],
           let real = try Release.read(Data(contentsOf: URL(fileURLWithPath: saved))) {
            // As a copy from before that release would be offered it.
            let older = updater(.offered(.init(release: real, refusal: nil)), having: "0.4.0")
            try draw("update-12-published-notes", UpdateWindow(updater: older, icon: icon))
        }

        try draw("question", UpdateQuestion(icon: icon) { _ in })

        store.removeObject(forKey: Settings.checkForUpdates)
        try draw("settings-off", SettingsPicture(updater: updater()))
        store.set(true, forKey: Settings.checkForUpdates)
        store.set(1_797_200_000.0, forKey: Settings.lastUpdateCheck)
        try draw("settings-on", SettingsPicture(updater: updater()))
    }
}
