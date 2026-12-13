import AppKit
import SwiftUI
import Testing
import UniformTypeIdentifiers

@testable import Notvm

/// Pictures of every step of the welcome, and of the moments inside them, in light and dark mode. They are drawn only
/// when NOTVM_SNAPSHOTS names a folder to put them in:
///
///     NOTVM_SNAPSHOTS=/tmp/welcome swift test --filter OnboardingSnapshots
@MainActor
@Suite(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_SNAPSHOTS"]?.isEmpty == false))
struct OnboardingSnapshots {
    /// One picture: its name, the step, and how the welcome and the settings are set up for it.
    struct Shot {
        let name: String
        let step: OnboardingView.Step
        var preset = OnboardingView.Preset()
        var system = Machine.System.linux
        var installer: String? = Installer.all.first?.id
        var settings: [String: Any] = [:]
    }

    static let shots: [Shot] = [
        Shot(name: "01-welcome", step: .hello),
        Shot(name: "02-system", step: .system),
        Shot(name: "03-system-windows", step: .system, system: .windows, installer: nil),
        Shot(name: "04-system-macos", step: .system, system: .macos, installer: Installer.macos.id),
        Shot(name: "05-disguise", step: .disguise),
        // The lens over each row in turn, under a different laptop's names each time.
        Shot(name: "06-disguise-lens-1", step: .disguise, preset: .init(lensRow: 0), settings: [Settings.model: "Dell XPS 15"]),
        Shot(name: "06-disguise-lens-2", step: .disguise, preset: .init(lensRow: 1),
             settings: [Settings.model: "Framework Laptop 13"]),
        Shot(name: "06-disguise-lens-3", step: .disguise, preset: .init(lensRow: 2)),
        Shot(name: "06-disguise-lens-4", step: .disguise, preset: .init(lensRow: 3),
             settings: [Settings.model: "HP EliteBook 840"]),
        Shot(name: "06-disguise-lens-5", step: .disguise, preset: .init(lensRow: 4), settings: [Settings.model: "ASUS Zenbook 14"]),
        Shot(name: "06-disguise-lens-6", step: .disguise, preset: .init(lensRow: 5), settings: [Settings.model: "Dell XPS 15"]),
        Shot(name: "07-disguise-revealed", step: .disguise, preset: .init(revealed: true),
             settings: [Settings.model: "HP EliteBook 840"]),
        Shot(name: "08-suspend", step: .suspend),
        Shot(name: "09-suspend-asleep", step: .suspend, preset: .init(asleep: true)),
        Shot(name: "10-habits", step: .habits, settings: [Settings.keepAwake: false]),
        Shot(name: "11-habits-menu-bar", step: .habits, preset: .init(peeking: true)),
        Shot(name: "12-habits-awake-and-told", step: .habits, preset: .init(banner: true),
             settings: [Settings.keepAwake: true]),
        Shot(name: "13-ready", step: .ready, settings: [Settings.model: "ASUS Zenbook 14"]),
        Shot(name: "14-ready-windows", step: .ready, system: .windows, installer: nil),
        Shot(name: "15-ready-zoom", step: .ready, preset: .init(zoomed: true)),
        Shot(name: "16-ready-made", step: .ready, preset: .init(covered: true)),
        Shot(name: "17-suspend-windows", step: .suspend, system: .windows, installer: nil),
        Shot(name: "18-suspend-macos", step: .suspend, system: .macos, installer: Installer.macos.id),
        Shot(name: "19-system-custom", step: .system, system: .custom, installer: nil),
        // A button as long as some languages make it, which the marks rise above rather than crowd.
        Shot(name: "20-ready-crowded", step: .ready, preset: .init(primary: "Eine Maschine mit Windows 11 erstellen"),
             system: .windows, installer: nil),
    ]

    @Test func renderEveryStep() throws {
        let folder = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_SNAPSHOTS"] ?? "")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // A library of its own, set before any is made, so that the user's machines are never read or touched.
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("snapshots-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let library = Library()
        let suite = "notvm-snapshots-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }

        for shot in Self.shots {
            for scheme in [ColorScheme.light, .dark] {
                library.preferredSystem = shot.system
                library.preferredInstaller = shot.installer
                for key in [Settings.model, Settings.menuBar, Settings.keepAwake, Settings.notify] {
                    store.removeObject(forKey: key)
                }
                for (key, value) in shot.settings { store.set(value, forKey: key) }
                let view = OnboardingView(step: shot.step, preset: shot.preset)
                    .environment(library)
                    .environment(\.stillFrame, true)
                    .environment(\.colorScheme, scheme)
                    .defaultAppStorage(store)
                    .frame(width: 720, height: 540)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2
                let image = try #require(renderer.cgImage, "\(shot.name) could not be drawn")
                let file = folder.appendingPathComponent("\(shot.name)-\(scheme == .dark ? "dark" : "light").png")
                let destination = try #require(CGImageDestinationCreateWithURL(file as CFURL, UTType.png.identifier as CFString, 1, nil))
                CGImageDestinationAddImage(destination, image, nil)
                #expect(CGImageDestinationFinalize(destination), "\(file.lastPathComponent) was not written")
            }
        }
    }
}
