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
        /// The film the first step offers; only the app's own copy has one.
        var film: URL?
        /// How far the download of the pick has got.
        var download: Downloads.State?
    }

    /// The film as the checkout has it, before it is put into the app.
    nonisolated static let film = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("Resources/Film.mp4")

    static let shots: [Shot] = [
        Shot(name: "01-welcome", step: .hello, film: film),
        Shot(name: "01-welcome-film", step: .hello, preset: .init(watching: true), film: film),
        Shot(name: "01-welcome-no-film", step: .hello),
        Shot(name: "02-system", step: .system),
        Shot(name: "02-system-arch", step: .system, installer: Pick.arch.installer?.id),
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
        Shot(name: "13-ready", step: .ready, settings: [Settings.model: "ASUS Zenbook 14"],
             download: .offered(offer(742_000_000))),
        Shot(name: "13-ready-looking", step: .ready, download: .finding),
        Shot(name: "13-ready-kept", step: .ready, download: .offered(offer(742_000_000, kept: true))),
        Shot(name: "13-ready-no-room", step: .ready, download: .offered(offer(40_000_000_000))),
        Shot(name: "13-ready-offline", step: .ready, download: .failed("The Mac isn’t reaching the internet.")),
        Shot(name: "14-ready-windows", step: .ready, system: .windows, installer: nil),
        Shot(name: "14-ready-intel", step: .ready,
             preset: .init(image: URL(fileURLWithPath: "/tmp/Win11_English_x64.iso")), system: .windows, installer: nil),
        // The zoom on its way, as the screen passes the welcome's edges, at its end, and the cover that takes its place,
        // which should be the same picture as the end.
        Shot(name: "15-ready-zoom-a-half", step: .ready, preset: .init(zoom: 0.5)),
        Shot(name: "15-ready-zoom-b-edges", step: .ready, preset: .init(zoom: 0.88)),
        Shot(name: "15-ready-zoom-c-end", step: .ready, preset: .init(zoomed: true)),
        Shot(name: "16-ready-made", step: .ready, preset: .init(covered: true)),
        Shot(name: "16-ready-made-windows", step: .ready, preset: .init(covered: true), system: .windows, installer: nil),
        Shot(name: "16-ready-made-macos", step: .ready, preset: .init(covered: true), system: .macos,
             installer: Installer.macos.id),
        Shot(name: "17-suspend-windows", step: .suspend, system: .windows, installer: nil),
        Shot(name: "18-suspend-macos", step: .suspend, system: .macos, installer: Installer.macos.id),
        Shot(name: "19-system-custom", step: .system, system: .custom, installer: nil),
        // A button as long as some languages make it, which the marks rise above rather than crowd.
        Shot(name: "20-ready-crowded", step: .ready, preset: .init(primary: "Eine Maschine mit Windows 11 erstellen"),
             system: .windows, installer: nil),
    ]

    nonisolated static func offer(_ bytes: Int64, kept: Bool = false) -> Downloads.Offer {
        Downloads.Offer(file: "debian-13.2.0-arm64-netinst.iso", url: Installer.all[0].folder, checksum: nil,
                        bytes: bytes, kept: kept)
    }

    @Test func renderEveryStep() throws {
        let folder = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_SNAPSHOTS"] ?? "")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // A library of its own, set before any is made, so that the user's machines are never read or touched.
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("snapshots-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let library = Library()
        library.downloads.freeBytes = { _ in 20_000_000_000 }
        library.downloads.showInDock = { _ in }
        library.downloads.measure(library)
        let suite = "notvm-snapshots-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }

        for shot in Self.shots {
            for scheme in [ColorScheme.light, .dark] {
                library.preferredSystem = shot.system
                library.preferredInstaller = shot.installer
                for installer in Installer.all { library.downloads.pose(installer, nil) }
                if let download = shot.download { library.downloads.pose(Installer.all[0], download) }
                for key in [Settings.model, Settings.menuBar, Settings.keepAwake, Settings.notify] {
                    store.removeObject(forKey: key)
                }
                for (key, value) in shot.settings { store.set(value, forKey: key) }
                let view = OnboardingView(step: shot.step, preset: shot.preset, film: shot.film)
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

/// The zoom at the end of the welcome is a match cut: its last frame and the flat cover that takes its place must be
/// the same picture, for every system, or the hand-off shows.
@MainActor
@Suite struct ZoomHandOff {
    @Test(arguments: [Machine.System.linux, .windows, .macos, .custom])
    func theZoomEndsExactlyOnTheCover(system: Machine.System) throws {
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("handoff-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let library = Library()
        library.preferredSystem = system
        library.preferredInstaller = Pick.standard(for: system).installer?.id
        func pixels(_ preset: OnboardingView.Preset) throws -> [UInt8] {
            let view = OnboardingView(step: .ready, preset: preset)
                .environment(library)
                .environment(\.stillFrame, true)
                .frame(width: 720, height: 540)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 1
            let image = try #require(renderer.cgImage)
            var bytes = [UInt8](repeating: 0, count: 720 * 540 * 4)
            let context = try #require(CGContext(
                data: &bytes, width: 720, height: 540, bitsPerComponent: 8, bytesPerRow: 720 * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
            context.draw(image, in: CGRect(x: 0, y: 0, width: 720, height: 540))
            return bytes
        }
        let end = try pixels(.init(zoomed: true)), cover = try pixels(.init(covered: true))
        var differing = 0, largest = 0
        for index in stride(from: 0, to: end.count, by: 4) {
            let d = (0..<3).map { abs(Int(end[index + $0]) - Int(cover[index + $0])) }.max() ?? 0
            largest = max(largest, d)
            if d > 6 { differing += 1 }
        }
        // Gradients may dither a level or two apart; no pixel may differ by more.
        #expect(differing == 0, "\(differing) pixels differ, by up to \(largest)")
    }
}
