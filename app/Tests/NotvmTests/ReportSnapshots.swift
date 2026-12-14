import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures of the report sheet, of what Settings and a machine's page gained for it, and of the menu items, in light
/// and dark. They are drawn only when NOTVM_SNAPSHOTS names a folder to put them in, and nothing is put on the screen:
///
///     NOTVM_SNAPSHOTS=/tmp/report swift test --filter ReportSnapshots
///
/// With NOTVM_CLI naming the notvm of a build, the report shown once made is a real one.
@MainActor
@Suite(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_SNAPSHOTS"]?.isEmpty == false))
struct ReportSnapshots {
    @Test func renderTheSheetAndTheMenus() async throws {
        let environment = ProcessInfo.processInfo.environment
        let folder = URL(fileURLWithPath: environment["NOTVM_SNAPSHOTS"] ?? "")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        // A library of its own, set before any is made, so that the user's machines are never read or touched.
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("snapshots-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.appendingPathComponent("lib").path, 1)
        let library = Library()
        let suite = "notvm-snapshots-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
        // No icon in the Dock, and no window is ever made.
        NSApplication.shared.setActivationPolicy(.prohibited)

        func machine(_ name: String, _ system: Machine.System) throws -> Machine {
            let disk = scratch.appendingPathComponent("\(name).img")
            try Data(count: 4).write(to: disk)
            let id = try #require(library.add(disk: disk))
            var machine = try #require(library.machines.first { $0.id == id })
            (machine.name, machine.system) = (name, system)
            library.update(machine)
            return machine
        }
        let debian = try machine("Debian", .linux)
        var windows = try machine("Windows 11", .windows)
        windows.stealth = true
        library.update(windows)
        let thrown = Machine(name: "debian-live", system: .linux, disk: scratch.appendingPathComponent("live.img").path)
        let kept = try #require(library.keepForReport(thrown))
        defer { library.discardKept(kept) }
        let made = try await report(of: windows, in: scratch, library: library)

        let said = "I closed the lid while Debian was installing. When I opened it again, the window stayed black."
        func sheet(_ request: ReportRequest, _ preset: ReportView.Preset = .init()) -> ReportView {
            var preset = preset
            preset.drawsButtons = true
            return ReportView(request: request, preset: preset)
        }
        let ofDebian = ReportRequest(mode: .bug, machine: debian.id)
        let ofWindows = ReportRequest(mode: .bug, machine: windows.id)
        let failed = "Cannot write the report: No space left on device (os error 28)"
        let shots: [(String, AnyView, width: CGFloat, height: CGFloat?)] = [
            ("report-1-bug", AnyView(sheet(ofDebian, .init(what: said))), 460, nil),
            ("report-2-bug-empty-hidden-machine", AnyView(sheet(ofWindows)), 460, nil),
            ("report-3-bug-no-machine", AnyView(sheet(.init(mode: .bug))), 460, nil),
            ("report-4-thrown-away", AnyView(sheet(.init(mode: .bug, machine: thrown.id, kept: kept))), 460, nil),
            ("report-5-collect", AnyView(sheet(.init(mode: .collect, machine: debian.id))), 460, nil),
            ("report-6-working", AnyView(sheet(ofDebian, .init(what: said, working: true))), 460, nil),
            ("report-7-failed", AnyView(sheet(ofDebian, .init(what: said, failure: failed))), 460, nil),
            // As it opens, and then all of it.
            ("report-8-made", AnyView(sheet(ofWindows, .init(made: made))), 460, nil),
            ("report-9-made-whole", AnyView(sheet(ofWindows, .init(made: made, whole: true))), 460, nil),
            ("settings", AnyView(SettingsView(tallest: 2000)), 440, nil),
            // As on a small MacBook, where it has to scroll.
            ("settings-short-screen", AnyView(SettingsView(tallest: 820)), 440, nil),
            ("machine-advanced", AnyView(MachineView(machine: debian)), 720, 900),
        ]
        library.page = .overview
        store.set(MachineTab.advanced.rawValue, forKey: "machineTab")
        for shot in shots {
            for scheme in [ColorScheme.light, .dark] {
                let view = shot.1.environment(library).defaultAppStorage(store).environment(\.colorScheme, scheme)
                let data = try await drawn(view, width: shot.width, height: shot.height, scheme: scheme)
                try data.write(to: folder.appendingPathComponent("\(shot.0)-\(scheme == .dark ? "dark" : "light").png"))
            }
        }

        let help = NSHostingMenu(rootView: HelpMenuItems(library: library))
        // The end of the sidebar's menu of a machine, with the items around the new one as they are in the app.
        let ofMachine = NSHostingMenu(rootView: Group {
            Button("Duplicate") {}
            Button("Show Disk in Finder") {}
            ReportMachineButton(library: library, machine: debian.id)
            Divider()
            Button("Remove…", role: .destructive) {}
        })
        for (name, menu) in [("menu-help", help), ("menu-machine-end", ofMachine)] {
            menu.update()
            for scheme in [ColorScheme.light, .dark] {
                let appearance = try #require(NSAppearance(named: scheme == .dark ? .darkAqua : .aqua))
                var data: Data?
                appearance.performAsCurrentDrawingAppearance {
                    let renderer = ImageRenderer(content: ReportMenuPicture(menu: menu).environment(\.colorScheme, scheme))
                    renderer.scale = 2
                    data = renderer.cgImage.flatMap { NSBitmapImageRep(cgImage: $0).representation(using: .png, properties: [:]) }
                }
                try #require(data).write(to: folder.appendingPathComponent(
                    "\(name)-\(scheme == .dark ? "dark" : "light").png"))
            }
        }
    }

    /// A grouped form is AppKit's underneath, which `ImageRenderer` leaves blank, so it is drawn by a hosting view that
    /// is in no window.
    private func drawn(_ view: some View, width: CGFloat, height: CGFloat?, scheme: ColorScheme) async throws -> Data {
        let host = NSHostingView(rootView: view.background(Color(nsColor: .windowBackgroundColor)))
        host.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
        host.frame = NSRect(x: 0, y: 0, width: width, height: height ?? host.fittingSize.height)
        host.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(100))
        // As tall as it settles on.
        if height == nil { host.frame.size.height = host.fittingSize.height }
        host.layoutSubtreeIfNeeded()
        let size = host.bounds.size
        let rep = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(size.width) * 2, pixelsHigh: Int(size.height) * 2,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0))
        rep.size = size
        host.cacheDisplay(in: host.bounds, to: rep)
        return try #require(rep.representation(using: .png, properties: [:]))
    }

    /// A report to show as made: a real one when there is a notvm to make it, and otherwise one written by hand.
    private func report(of machine: Machine, in scratch: URL, library: Library) async throws -> MadeReport {
        let out = scratch.appendingPathComponent("notvm-report-2026-12-14-101500")
        if let program = ProcessInfo.processInfo.environment["NOTVM_CLI"], !program.isEmpty {
            var environment = ProcessInfo.processInfo.environment
            environment["HOME"] = scratch.appendingPathComponent("home").path
            environment["NOTVM_LIBRARY"] = library.folder.path
            try Data("[notvm] starting\nnotvm: the disk is busy\n".utf8).write(to: library.log(of: machine.id))
            var options = ReportOptions(machine: machine.id)
            options.include.subtract([.systemCrashes, .systemLog])
            options.hideMadeUp = true
            options.description = "The window stayed black."
            let done = await Library.execute(
                URL(fileURLWithPath: program), options.arguments(out: out, issueURL: true), environment: environment,
                input: Data(options.description.utf8))
            return try #require(MadeReport.parse(done?.out ?? ""), "\(done?.err ?? "notvm did not run")")
        }
        for (name, words) in [
            ("summary.txt", "# notvm report\n\nNot sent anywhere.\n\n## What happened\n\nThe window stayed black.\n"),
            ("system.txt", "macOS 26.6.2\n"), ("machine/settings.txt", "system: Windows\ncpus: 6\n"),
            ("machine/log.txt", "[notvm] starting\n"),
        ] {
            let file = out.appendingPathComponent(name)
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(words.utf8).write(to: file)
        }
        let issue = "https://github.com/ethandadev/notvm/issues/new?template=bug_report.yml&title=The%20window"
            + "%20stayed%20black.&what-happened=The%20window%20stayed%20black.&version=0.5.0&mac=Mac15%2C11"
            + "&settings=system%3A%20Windows%0Acpus%3A%206"
        return MadeReport(folder: out, issue: URL(string: issue))
    }
}

/// A menu's items as SwiftUI hands them to AppKit, drawn as a menu.
private struct ReportMenuPicture: View {
    let menu: NSMenu

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(menu.items.enumerated()), id: \.offset) { _, item in
                if item.isSeparatorItem {
                    Rectangle().fill(.separator).frame(height: 1).padding(.vertical, 5).padding(.horizontal, 10)
                } else {
                    HStack {
                        Text(item.title)
                        Spacer(minLength: 24)
                        Text(shortcut(item)).foregroundStyle(.secondary)
                    }
                    .foregroundStyle(item.isEnabled ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
                    .padding(.horizontal, 15)
                    .frame(height: 24)
                }
            }
        }
        .font(.system(size: 13))
        .padding(.vertical, 5)
        .frame(minWidth: 220, alignment: .leading)
        .fixedSize()
        .background(Color(nsColor: .windowBackgroundColor), in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.separator, lineWidth: 0.5))
        .padding(20)
        .background(Color(nsColor: .underPageBackgroundColor))
    }

    private func shortcut(_ item: NSMenuItem) -> String {
        guard !item.keyEquivalent.isEmpty else { return "" }
        let flags = item.keyEquivalentModifierMask
        return (flags.contains(.shift) ? "⇧" : "") + (flags.contains(.command) ? "⌘" : "")
            + item.keyEquivalent.uppercased()
    }
}
