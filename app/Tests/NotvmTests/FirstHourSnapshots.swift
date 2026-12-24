import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures of what a new user sees between the download and a working machine, in light and dark. They are drawn only
/// when NOTVM_FIRSTHOUR_SNAPSHOTS names a folder, without a window on the screen, so glass and blur do not show as they
/// would:
///
///     NOTVM_FIRSTHOUR_SNAPSHOTS=/tmp/first swift test --filter FirstHourSnapshots
@MainActor
@Suite(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_FIRSTHOUR_SNAPSHOTS"]?.isEmpty == false), .serialized)
struct FirstHourSnapshots {
    private func draw(
        _ name: String, width: CGFloat, height: CGFloat, _ view: some View, before: () -> Void = {}
    ) async throws {
        let folder = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_FIRSTHOUR_SNAPSHOTS"] ?? "")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for scheme in [ColorScheme.light, .dark] {
            before()
            let hosting = NSHostingView(rootView: view
                .frame(width: width, height: height)
                .background(Color(nsColor: .windowBackgroundColor))
                .environment(\.colorScheme, scheme))
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled],
                                  backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            window.contentView = hosting
            defer { window.contentView = NSView() }
            hosting.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(400))
            hosting.layoutSubtreeIfNeeded()
            let picture = try #require(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
            hosting.cacheDisplay(in: hosting.bounds, to: picture)
            let data = try #require(picture.representation(using: .png, properties: [:]))
            try data.write(to: folder.appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light").png"))
        }
    }

    /// A library of its own, whose downloads only show what they are told.
    private func library() throws -> (Library, URL) {
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("first-\(UUID().uuidString)")
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let library = Library()
        library.stillLife = true
        library.downloads.stillLife = true
        return (library, scratch)
    }

    @Test func installersUnderWay() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        library.downloads.pose(Installer.all[0], .fetching(
            DownloadProgress(done: 260_000_000, total: 742_000_000, secondsLeft: 70)))
        library.downloads.pose(Installer.all[1], .fetching(DownloadProgress(done: 1_200_000_000, total: nil)))
        library.downloads.pose(Installer.all[2], .checking)
        try await draw("installers", width: 640, height: 560, InstallersView().environment(library))
    }

    @Test func installersWithoutRoom() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        library.downloads.freeBytes = { _ in 3_200_000_000 }
        library.downloads.measure(library)
        for (installer, bytes) in [(Installer.all[0], Int64(742_000_000)), (Installer.all[1], 4_000_000_000)] {
            library.downloads.pose(installer, .offered(Downloads.Offer(
                file: "\(installer.shortName.lowercased().replacingOccurrences(of: " ", with: "-")).iso",
                url: installer.folder, checksum: nil, bytes: bytes, kept: false)))
        }
        try await draw("installers-room", width: 640, height: 420, InstallersView().environment(library))
    }

    @Test func downloadsEverywhere() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        library.downloads.showInDock = { _ in }
        library.downloads.pose(Installer.all[0], .fetching(
            DownloadProgress(done: 260_000_000, total: 742_000_000, secondsLeft: 70)))
        library.downloads.pose(Installer.all[1], .checking)
        library.downloads.pose(Installer.all[2], .failed(
            Downloads.words(of: URLError(.networkConnectionLost))), begun: true)
        try await draw("overview-downloads", width: 640, height: 400, OverviewView().environment(library))
        let overall = try #require(library.downloads.overall)
        try await draw("sidebar-ring", width: 230, height: 90, List {
            HStack {
                Label("Get an Installer", systemImage: "arrow.down.circle")
                Spacer(minLength: 4)
                DownloadIndicator(overall: overall)
            }
        }.listStyle(.sidebar))
        let dock = DockPictureView(frame: NSRect(x: 0, y: 0, width: 128, height: 128))
        dock.progress = 0.35
        let picture = try #require(dock.bitmapImageRepForCachingDisplay(in: dock.bounds))
        dock.cacheDisplay(in: dock.bounds, to: picture)
        try #require(picture.representation(using: .png, properties: [:])).write(to: URL(
            fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_FIRSTHOUR_SNAPSHOTS"]!)
            .appendingPathComponent("dock.png"))
    }

    @Test func newMachineWithAnIntelImage() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        try await draw("new-machine-intel", width: 460, height: 620, NewMachineView { _ in }.environment(library)) {
            FirstImage.shared.url = URL(fileURLWithPath: "/tmp/ubuntu-24.04-live-server-amd64.iso")
        }
    }

    @Test func theWelcomeUnderADraggedFile() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        try await draw("welcome-drop", width: 720, height: 540, OnboardingView(step: .system, film: nil)
            .overlay { DropHighlight(words: "Drop to install from this file") }
            .environment(library)
            .environment(\.stillFrame, true))
    }

    @Test func theChecklistOfANewMachine() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        let machine = Machine(name: "Debian", system: .linux, disk: scratch.appendingPathComponent("d.img").path)
        try await draw("checklist", width: 640, height: 300,
                       Form { ChecklistSection(machine: machine) { _ in } }.formStyle(.grouped).environment(library))
    }

    @Test func theQuestionAfterAnInstall() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        var machine = Machine(name: "Debian", system: .linux, disk: scratch.appendingPathComponent("d.img").path)
        machine.installer = "/tmp/debian.iso"
        let key = InstallBanner.key(machine.id)
        defer { UserDefaults.standard.removeObject(forKey: key) }
        UserDefaults.standard.set(InstallBanner.State.shown.rawValue, forKey: key)
        try await draw("install-banner", width: 680, height: 90, InstalledBanner(machine: machine).environment(library))
        try await draw("install-banner-narrow", width: 480, height: 130,
                       InstalledBanner(machine: machine).environment(library))
    }

    @Test func theHelpersLines() async throws {
        let (library, scratch) = try library()
        defer { try? FileManager.default.removeItem(at: scratch) }
        let machine = Machine(name: "Debian", system: .linux, disk: scratch.appendingPathComponent("d.img").path)
        try await draw("helper-lines", width: 520, height: 240,
                       HelperCommands(machine: machine).font(.caption).padding().environment(library))
    }
}
