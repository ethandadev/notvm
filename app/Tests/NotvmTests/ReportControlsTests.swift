import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// The controls that lead to a report, or turn the debug log on, worked as the keyboard, a menu and VoiceOver work
/// them. No window is ordered in and no menu is opened.
@MainActor
@Suite(.serialized)
struct ReportControls {
    /// A library of its own with one machine in it, which watches no real one.
    private func world() throws -> (folder: URL, library: Library, machine: Machine) {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("controls-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
        let library = Library()
        library.stillLife = true
        let disk = folder.appendingPathComponent("m.img")
        try Data("disk".utf8).write(to: disk)
        let id = try #require(library.add(disk: disk))
        return (folder, library, try #require(library.machines.first { $0.id == id }))
    }

    /// Chooses the item of `view`'s menu that is called `title`.
    private func choose(_ title: String, of view: some View) throws {
        let menu = NSHostingMenu(rootView: view)
        menu.update()
        let item = menu.indexOfItem(withTitle: title)
        try #require(item >= 0, "no item \(title) among \(menu.items.map(\.title))")
        try #require(menu.items[item].isEnabled, "\(title) is greyed out")
        menu.performActionForItem(at: item)
    }

    @Test func theMenusOpenTheReportSheet() async throws {
        let (folder, library, machine) = try world()
        defer { try? FileManager.default.removeItem(at: folder) }
        NSApplication.shared.setActivationPolicy(.prohibited)

        for (title, mode) in [("Report a Bug…", ReportRequest.Mode.bug), ("Collect Diagnostics…", .collect)] {
            library.reporting = nil
            try choose(title, of: HelpMenuItems(library: library))
            try await until("the report sheet") { library.reporting != nil }
            #expect(library.reporting?.mode == mode && library.reporting?.machine == nil, "\(title)")
        }

        let item = "Report a Problem with This Machine…"
        library.page = .machine(machine.id)
        // The Machine menu of the menu bar, and the menu of the machine's row in the sidebar.
        for menu in [AnyView(MachineCommands(library: library).machineItems),
                     AnyView(MachineMenu(machine: machine).environment(library))] {
            library.reporting = nil
            try choose(item, of: menu)
            try await until("the report sheet") { library.reporting != nil }
            #expect(library.reporting?.mode == .bug && library.reporting?.machine == machine.id)
        }
    }

    private func first<V: NSView>(_ type: V.Type, in view: NSView) -> V? {
        (view as? V) ?? view.subviews.lazy.compactMap { first(type, in: $0) }.first
    }

    /// A window holding `view` that is never ordered in.
    private func window(of view: some View, height: CGFloat) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 720, height: height), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: view)
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }

    /// Return as the app hands it on: first to any button that has it for its own, then to where the typing is.
    private func pressReturn(in window: NSWindow, with flags: NSEvent.ModifierFlags = []) throws {
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber,
            context: nil, characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36))
        if !window.performKeyEquivalent(with: event) { window.firstResponder?.keyDown(with: event) }
    }

    /// The sheet in a window, which shows its buttons in the toolbar. A sheet cannot be put up without being seen, and
    /// only a sheet makes a button its default of its own accord: so this holds Make Report to the shortcut it is
    /// given, which is what keeps it from being that default.
    @Test func makeReportTakesCommandReturnAndLeavesReturnToWhatHappened() async throws {
        // A notvm of the test's own, which only notes that it was run.
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("root-\(UUID().uuidString)")
        let program = root.appendingPathComponent("target/release/notvm")
        try FileManager.default.createDirectory(at: program.deletingLastPathComponent(),
                                                withIntermediateDirectories: true)
        let ran = root.appendingPathComponent("ran")
        try Data("#!/bin/sh\ncat > '\(ran.path)'\necho 'report: \(root.path)/made'\n".utf8).write(to: program)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
        defer { try? FileManager.default.removeItem(at: root) }
        // Read as the library is made, and taken away again before anything else can run.
        setenv("NOTVM_ROOT", root.path, 1)
        let made = Result { try world() }
        unsetenv("NOTVM_ROOT")
        let (folder, library, machine) = try made.get()
        defer { try? FileManager.default.removeItem(at: folder) }
        NSApplication.shared.setActivationPolicy(.prohibited)

        let host = NSHostingView(rootView: ReportView(request: ReportRequest(mode: .bug, machine: machine.id))
            .environment(library))
        host.sceneBridgingOptions = [.toolbars]
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 460, height: 800), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.contentView = NSView() }
        host.layoutSubtreeIfNeeded()
        try await until("the sheet's text to be there") { first(NSTextView.self, in: host) != nil }
        let editor = try #require(first(NSTextView.self, in: host))

        #expect(window.makeFirstResponder(editor))
        editor.insertText("one", replacementRange: editor.selectedRange())
        try pressReturn(in: window)
        editor.insertText("two", replacementRange: editor.selectedRange())
        try await Task.sleep(for: .milliseconds(800))
        #expect(editor.string == "one\ntwo")
        #expect(!FileManager.default.fileExists(atPath: ran.path), "Return made the report")

        try pressReturn(in: window, with: .command)
        // What was typed is what notvm was given. The file is there before all of it is.
        try await until("notvm to be given what was typed") {
            (try? String(contentsOf: ran, encoding: .utf8)) == "one\ntwo"
        }
        #expect((try? String(contentsOf: ran, encoding: .utf8)) == "one\ntwo")
        #expect(!window.isVisible)
    }

    /// Presses the switch that VoiceOver reads after the words `label`, as a form has it.
    private func press(switchAfter label: String, in element: Any) -> Bool {
        guard let element = element as? NSObject else { return false }
        func value(_ key: String, of element: NSObject) -> Any? {
            element.responds(to: NSSelectorFromString(key)) ? element.value(forKey: key) : nil
        }
        let children = (value("accessibilityChildren", of: element) as? [Any] ?? []).compactMap { $0 as? NSObject }
        for (words, next) in zip(children, children.dropFirst())
        where value("accessibilityValue", of: words) as? String == label
            && value("accessibilityRole", of: next) as? String == NSAccessibility.Role.checkBox.rawValue {
            next.perform(NSSelectorFromString("accessibilityPerformPress"))
            return true
        }
        return children.contains { press(switchAfter: label, in: $0) }
    }

    /// Listens where a machine running `disk` would, and hands back the first line it is sent.
    private func machineListening(on disk: String) throws -> (line: Task<String?, Never>, socket: String) {
        let real = try #require(realpath(disk, nil))
        defer { free(real) }
        let folder = "/tmp/notvm-\(getuid())"
        mkdir(folder, 0o700)
        let path = folder + "/" + Control.socketName(String(cString: real))
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: Array(path.utf8)) }
        let listener = socket(AF_UNIX, SOCK_STREAM, 0)
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(listener, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        try #require(bound == 0 && listen(listener, 1) == 0)
        let line = Task.detached { () -> String? in
            defer { close(listener) }
            // Not for ever, if nothing is sent.
            var waiting = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
            guard poll(&waiting, 1, 60_000) == 1 else { return nil }
            let connection = accept(listener, nil, nil)
            defer { close(connection) }
            var bytes = [UInt8](repeating: 0, count: 256)
            let length = read(connection, &bytes, bytes.count)
            _ = write(connection, "ok\n", 3)
            return length > 0 ? String(decoding: bytes[..<length], as: UTF8.self) : nil
        }
        return (line, path)
    }

    @Test func theDebugLogSwitchTellsARunningMachine() async throws {
        let (folder, library, machine) = try world()
        defer { try? FileManager.default.removeItem(at: folder) }
        // The switch for every machine, which would keep this one's debug log on, is off unless a user set it.
        try #require(!UserDefaults.standard.bool(forKey: Settings.debugLog))
        library.pose(machine.id, .init(running: true))
        NSApplication.shared.setActivationPolicy(.prohibited)
        // SwiftUI describes its controls only once an assistive app asks; this asks as one would.
        NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                                     with: NSNumber(value: true), with: "AXEnhancedUserInterface")
        let suite = "notvm-controls-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
        store.set(MachineTab.advanced.rawValue, forKey: "machineTab")
        let window = window(
            of: MachineView(machine: machine).environment(library).defaultAppStorage(store), height: 2000)
        defer { window.contentView = NSView() }
        let page = try #require(window.contentView)

        for request in ["log debug\n", "log normal\n"] {
            let fake = try machineListening(on: machine.disk)
            defer { unlink(fake.socket) }
            // The page is not there at once. The switch is pressed the first time it is found, and only then.
            try await until("the switch for the debug log") { press(switchAfter: "Debug log", in: page) }
            #expect(await fake.line.value == request)
            try await Task.sleep(for: .milliseconds(300))
        }
        #expect(!window.isVisible)
    }
}
