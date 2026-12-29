import SwiftUI
import UniformTypeIdentifiers
import UserNotifications

@main
struct NotvmApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @State private var library: Library
    @State private var wifi = WiFi()
    @State private var bluetooth = Bluetooth()
    @State private var connections = Connections()
    @AppStorage(Settings.menuBar) private var menuBar = true

    init() {
        let library = Library()
        _library = State(initialValue: library)
        // The Dock menu gets the library as soon as it exists, not when the window first appears.
        AppDelegate.launching = library
        library.startWatchingMac()
        ShowShortcut.shared.start(library)
    }

    var body: some Scene {
        Window("notvm", id: "main") {
            ContentView()
                .environment(library)
                .environment(wifi)
                .environment(bluetooth)
                .environment(connections)
                .frame(minWidth: 780, minHeight: 600)
                .onAppear { delegate.library = library }
                // Links, and files opened from the Finder or dropped on the Dock icon; the window is brought back for them.
                .onOpenURL { library.opened($0) }
        }
        .defaultSize(width: 940, height: 660)
        .commands {
            SidebarCommands()
            MachineCommands(library: library)
            CarryCommands(library: library)
            HelpCommands(library: library)
            UpdateCommands()
        }

        Window("Send to Another Mac", id: TransferView.window) { TransferView().environment(library) }.windowResizability(.contentSize).restorationBehavior(.disabled)

        Window("Keyboard Shortcuts", id: "shortcuts") { ShortcutSheet(library: library) }
            .windowResizability(.contentSize)

        Window("Storage", id: "storage") { StoragePage().environment(library) }.defaultSize(width: 620, height: 640).restorationBehavior(.disabled)

        WindowGroup("x86-64 Programs", id: "x86", for: UUID.self) { $id in X86SetupWindow(id: id).environment(library) }
            .defaultSize(width: 620, height: 640).restorationBehavior(.disabled)

        SwiftUI.Settings { SettingsView().environment(library) }
        UpdateScene(library: library)

        MenuBarExtra(isInserted: $menuBar) {
            MenuBarMenu().environment(library)
        } label: {
            MenuBarIcon(library: library)
        }
    }
}

/// The menu bar item's label as the app has it. It is there from the start, also when the main window is put away before
/// it has appeared, so the library learns here how to bring that window back.
struct MenuBarIcon: View {
    let library: Library
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        MenuBarLabel(running: library.running.count, busy: !MenuBarWatch.shared.busy.isEmpty)
            .onAppear {
                library.showMainWindow = { openWindow(id: "main") }; library.showStorage = { openWindow(id: "storage") }
                MenuBarWatch.shared.start(library)
            }
    }
}

/// The menu bar icon, with the number of machines that run beside it when any do.
struct MenuBarLabel: View {
    let running: Int
    /// Whether any of them is at work, which a dot says.
    var busy = false

    var body: some View {
        HStack(spacing: 3) {
            Image(nsImage: busy ? BusyMark.image : LaptopMark.image)
            if running > 0 { Text(running, format: .number).monospacedDigit() }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(running == 0 ? Text("notvm")
            : busy ? Text("notvm, \(running) running, busy") : Text("notvm, \(running) running"))
    }
}

/// Asks before quitting leaves machines on their own.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    /// The library the app made at launch, before any window or delegate callback.
    static var launching: Library?
    var library: Library? { didSet { dock.library = library } }
    private let dock = DockMenuTarget()

    /// A click in the Dock with only the small floating window up opens the main window, as with none at all.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        guard hasVisibleWindows, !sender.windows.contains(where: { $0.isVisible && $0.canBecomeMain }) else { return true }
        library?.showMainWindow?()
        return false
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        if library == nil { library = Self.launching }
        // Before launching ends, so that the click that opened the app is heard. A program on its own has no centre.
        if Bundle.main.bundleIdentifier != nil {
            let center = UNUserNotificationCenter.current()
            center.delegate = self
            center.setNotificationCategories(NotificationRoute.categories)
        }
    }

    /// Whether the main window is put away as the app opens: only at login, when that was chosen, and when there is a
    /// menu bar item to bring it back from. Not before the welcome has been seen, which is on that window.
    nonisolated static func startsInMenuBar(atLogin: Bool, defaults: UserDefaults) -> Bool {
        atLogin && defaults.bool(forKey: Settings.startInMenuBar) && defaults.bool(forKey: Settings.onboarded)
            && defaults.object(forKey: Settings.menuBar) as? Bool != false
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // The event that opened the app says whether it was opened as a login item.
        let event = NSAppleEventManager.shared().currentAppleEvent
        let atLogin = event?.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
        guard Self.startsInMenuBar(atLogin: atLogin, defaults: .standard) else { return }
        for window in NSApp.windows where window.identifier?.rawValue.hasPrefix("main") == true {
            // One asking something stays.
            if window.attachedSheet == nil { window.close() }
        }
    }

    /// Right-clicking the Dock icon: the machines, each with what can be done to it.
    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        if library == nil { library = Self.launching }
        guard let library else { return nil }
        let entries = DockMenu.entries(library.machines, state: { machine in
            MachineState(running: library.running.contains(machine.id), paused: library.statuses[machine.id]?.paused == true,
                         suspended: library.isSuspended(machine), template: machine.template == true)
        }, busy: { library.busy.contains($0.id) || library.suspending.contains($0.id) },
           suspending: { library.suspending.contains($0.id) })
        return DockMenu.menu(for: entries, target: dock)
    }

    /// Quitting while a disk is being copied, or an installer fetched.
    static func unfinishedAlert(copying: Bool) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = copying
            ? String(localized: "A disk is still being copied") : String(localized: "A download is not finished")
        alert.informativeText = copying
            ? String(localized: "Quitting now can leave a copy that is not listed, or a machine that is half restored.")
            : String(localized: "Quitting stops it, and it starts from the beginning next time.")
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.addButton(withTitle: String(localized: "Quit Anyway"))
        return alert
    }

    /// Quitting while a machine is being written out to be carried on later.
    static func suspendingAlert() -> NSAlert {
        let alert = NSAlert()
        alert.messageText = String(localized: "A machine is still being suspended")
        alert.informativeText = String(localized: "Quitting now can leave changed settings that do not fit its saved state.")
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.addButton(withTitle: String(localized: "Quit Anyway"))
        return alert
    }

    /// The answer of the button `runningAlert` adds after its three.
    static let suspendAndQuit = NSApplication.ModalResponse(rawValue: NSApplication.ModalResponse.alertThirdButtonReturn.rawValue + 1)

    /// Quitting while machines are running. `canSuspend` says that every one of them can be saved as it is.
    static func runningAlert(count: Int, canSuspend: Bool, planned: Bool = false) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = count == 1 ? String(localized: "A machine is running") : String(localized: "Machines are running")
        alert.informativeText = count == 1 ? String(localized: """
            Shut Down and Quit asks the machine to turn itself off, then quits notvm. Leave Running quits notvm and the \
            machine keeps running.
            """) : String(localized: """
            Shut Down and Quit asks each machine to turn itself off, then quits notvm. Leave Running quits notvm and \
            the machines keep running.
            """)
        alert.addButton(withTitle: String(localized: "Shut Down and Quit"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.addButton(withTitle: String(localized: "Leave Running"))
        if canSuspend {
            alert.informativeText += " " + (count == 1
                ? String(localized: "Suspend and Quit saves it as it is, to go on from there next time.")
                : String(localized: "Suspend and Quit saves each one as it is, to go on from there next time."))
            alert.addButton(withTitle: String(localized: "Suspend and Quit"))
        }
        if planned {
            alert.informativeText += " " + String(localized: "A shutdown planned for later is called off if you leave it running.")
        }
        return alert
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        // An update partway is stopped, or seen through, before anything else is asked.
        if Updater.shared.holdQuit(ask: { self.applicationShouldTerminate(sender) },
                                   reply: { sender.reply(toApplicationShouldTerminate: $0) }) { return .terminateLater }
        guard let library else { return .terminateNow }
        let copying = !library.busy.isEmpty || !library.working.isEmpty
        if copying || !library.downloads.active.isEmpty {
            if Self.unfinishedAlert(copying: copying).runModal() == .alertFirstButtonReturn {
                return .terminateCancel
            }
        }
        if !library.suspending.isEmpty, Self.suspendingAlert().runModal() == .alertFirstButtonReturn {
            return .terminateCancel
        }
        guard !library.running.isEmpty else {
            library.noteRunningAtQuit([])
            return .terminateNow
        }
        let alert = Self.runningAlert(count: library.running.count, canSuspend: library.canSuspendAll,
                                      planned: !MenuBarWatch.shared.plans.isEmpty)
        let answer = alert.runModal()
        let were = library.running
        switch answer {
        case Self.suspendAndQuit:
            library.callOffRestarts()
            // The app stays when a machine could not be saved, and has said which.
            Task {
                let done = await library.suspendAll().isEmpty
                if done { library.noteRunningAtQuit(were) }
                sender.reply(toApplicationShouldTerminate: done)
            }
            return .terminateLater
        case .alertFirstButtonReturn:
            library.callOffRestarts()
            library.running.forEach { library.shutDown($0) }
            // The alert below speaks for one that does not.
            library.callOffShutDownWaits()
            Task {
                // A system may refuse, or ask its user first; the app then stays.
                for _ in 0..<90 where !library.running.isEmpty { try? await Task.sleep(for: .seconds(1)) }
                if !library.running.isEmpty {
                    library.alert(String(localized: "notvm is still open"), String(localized: """
                        A machine has not shut down. Look at its window, or use Force Stop.
                        """))
                }
                if library.running.isEmpty { library.noteRunningAtQuit(were) }
                sender.reply(toApplicationShouldTerminate: library.running.isEmpty)
            }
            return .terminateLater
        case .alertThirdButtonReturn:
            library.noteRunningAtQuit(were, left: true)
            return .terminateNow
        default:
            return .terminateCancel
        }
    }
}

enum Page: Hashable {
    case overview
    case installers
    case machine(UUID)

    /// As it is kept between launches. A page that no longer exists (Wi-Fi and Bluetooth were pages once) is read as none.
    var stored: String {
        switch self {
        case .overview: "overview"
        case .installers: "installers"
        case .machine(let id): id.uuidString
        }
    }

    init?(stored: String) {
        let pages: [Page] = [.overview, .installers]
        if let page = pages.first(where: { $0.stored == stored }) {
            self = page
        } else if let id = UUID(uuidString: stored) {
            self = .machine(id)
        } else {
            return nil
        }
    }
}

struct MachineCommands: Commands {
    let library: Library
    @Environment(\.openWindow) private var openWindow

    private var selected: Machine? { library.commandTarget }
    private var running: Bool { selected.map { library.running.contains($0.id) } ?? false }
    private var paused: Bool { selected.flatMap { library.statuses[$0.id]?.paused } ?? false }
    private var busy: Bool { selected.map { library.busy.contains($0.id) } ?? false }
    private var template: Bool { selected?.template == true }
    private var suspended: Bool { selected.map { library.isSuspended($0) } ?? false }
    private var controls: Bool { selected?.hasControls ?? false }
    /// Being saved, when it is not to be told anything else.
    private var suspending: Bool { selected.map { library.suspending.contains($0.id) } ?? false }

    var body: some Commands {
        // Under the system's Undo, which stays for what is typed.
        CommandGroup(after: .undoRedo) {
            Button("Put Back Removed Machine") {
                openWindow(id: "main")
                library.putBackLastRemoved()
            }
            .help("List the machine last removed again, with its disk as it was kept")
            .disabled(!library.canPutBack)
        }
        CommandGroup(before: .toolbar) {
            ViewMenuItems(library: library)
            Divider()
        }
        CommandGroup(replacing: .newItem) {
            Button("New Machine…") {
                openWindow(id: "main")
                library.creating = true
            }
            .keyboardShortcut("n")
            Button("Use an Existing Disk…") {
                openWindow(id: "main")
                library.adding = true
            }
            .keyboardShortcut("o")
            Button("Send to Another Mac…") { openWindow(id: TransferView.window) }
        }
        CommandMenu("Machine") { machineItems }
    }

    /// The Machine menu's items, by themselves so that a picture of the app can draw them. What is seldom used is in
    /// submenus.
    @ViewBuilder var machineItems: some View {
        Button(suspended ? "Resume" : "Start") { if let selected { library.start(selected) } }
            .keyboardShortcut("r")
            .disabled(selected == nil || running || busy || template)
        Button("Shut Down") { if let selected { library.shutDown(selected.id) } }
            .keyboardShortcut(".")
            .disabled(!running || suspending)
        Button("Restart…") {
            openWindow(id: "main")
            library.restartAsked = selected.map { Restart.Request(machine: $0.id) }
        }
        .help("Shut the machine down, then start it again")
        .disabled(!(selected.map { library.canRestart($0) } ?? false))
        Button("Force Stop…") {
            openWindow(id: "main")
            library.stopping = selected?.id
        }
        .disabled(!running)
        Button(paused ? "Resume" : "Pause") { if let selected { library.togglePause(selected.id) } }
            .keyboardShortcut("p")
            .disabled(!running || !controls || suspending)
        Button("Suspend") { if let selected { library.suspend(selected.id) } }
            .keyboardShortcut("s", modifiers: [.command, .option])
            .disabled(!running || !controls || selected?.disposable == true || suspending)
        Menu("All Machines") { allMachinesItems }
        Divider()
        Button("Show Window") { if let selected { library.showWindow(of: selected.id) } }
            .keyboardShortcut("w", modifiers: [.command, .shift])
            .disabled(!running)
        Button("Quick Look") {
            openWindow(id: "main")
            if library.previewing != nil {
                library.closePreview()
            } else if let selected {
                library.preview(selected.id)
            }
        }
        .keyboardShortcut("y")
        // Also with a card's preview up over All Machines, where nothing is selected, to close it.
        .disabled(selected == nil && library.previewing == nil)
        Button("Enter Immersive Mode") { if let selected { library.enterImmersive(selected.id) } }
            .keyboardShortcut(selected?.immersiveChoices().shortcut(.immersive).menuEquivalent)
            .disabled(!running || !controls || paused)
        Menu("Window and Screen Size") { windowItems }
        Menu("Pictures and Recordings") { pictureItems }
        Divider()
        Button("Type Clipboard into Machine") { if let selected { library.typeClipboard(into: selected.id) } }
            .keyboardShortcut("v", modifiers: [.command, .shift])
            .disabled(!running || !controls || paused)
        if let selected { MuteButton(library: library, machine: selected.id) }
        Button("Send Files…") {
            if let selected {
                openWindow(id: "main")
                library.chooseFilesToSend(to: selected.id)
            }
        }
        .help("Send files of this Mac into the machine")
        .disabled(!running || !controls || paused)
        Button("Eject USB Sticks") { if let selected { Task { await library.ejectSticks(selected.id) } } }
            .help(Library.ejectHelp)
            .disabled(!(selected.map { library.canEjectSticks($0.id) } ?? false))
        Button("Send Control-Alt-Delete") { if let selected { library.sendControlAltDelete(selected.id) } }
            .disabled(!running || !controls || paused)
        SendKeysMenu(library: library, machine: selected)
        Divider()
        Button("Take Snapshot") {
            if let machine = selected { Task { await library.takeSnapshotAnnounced(of: machine) } }
        }
        .keyboardShortcut("s")
        .help("Keep the disk as it is now, to go back to")
        .disabled(selected == nil || running || busy || !controls)
        Button(template ? "New Machine from Template" : "Duplicate") {
            if let machine = selected { Task { await library.duplicateAnnounced(machine) } }
        }
        .keyboardShortcut("d")
        .help("Make another machine with a copy of this one’s disk")
        .disabled(selected == nil || running || busy)
        Button("Rename") {
            openWindow(id: "main")
            let id = selected?.id
            // Not given back to where it was, which would take it from the name's field.
            library.keyboardWasAt = nil
            library.closePreview()
            SidebarState.shared.renaming = id
        }
        .keyboardShortcut(SidebarState.f2, modifiers: [])
        .help("Change the machine’s name in the sidebar")
        .disabled(selected == nil)
        Button("Export…") { if let selected { library.exportWithPanel(selected) } }
            .keyboardShortcut("e")
            .help("Save the machine as one file, which notvm on another Mac can open")
            .disabled(selected == nil || running || busy)
        Divider()
        Menu("Disk and SSH") { diskItems }
        Button("Run x86-64 Programs…") { if let selected { openWindow(id: "x86", value: selected.id) } }
            .help("Set the Linux machine up to run programs made for x86-64")
            .disabled(!(selected.map { X86Setup.isFor($0) } ?? false))
        ReportMachineButton(library: library, machine: selected?.id)
        Divider()
        Button("Remove…") {
            openWindow(id: "main")
            let machine = selected
            library.closePreview()
            library.removing = machine
        }
        .disabled(selected == nil || running || busy)
    }

    /// What is done to every running machine at once.
    @ViewBuilder private var allMachinesItems: some View {
        StartPinnedButton(library: library)
        Button("Suspend All") { Task { await library.suspendAll() } }
            .help("Save every running machine as it is, one after another, and stop it")
            .disabled(library.running.count < 2 || library.suspendingAllAt != nil)
        PauseAllButton(library: library)
        Button("Shut Down All") { library.shutDownAll() }
            .help("Ask every running machine to turn itself off")
            .disabled(library.running.count < 2)
    }

    /// Where the machine's screen is seen, and how large it is.
    @ViewBuilder private var windowItems: some View {
        KeepOnTopButton(library: library, machine: selected)
        Button(selected != nil && library.floating == selected?.id ? "Close Small Window" : "Float Small Window") {
            if let selected { library.toggleFloating(selected.id) }
        }
        .help("Keep the machine’s screen in a small window over everything else")
        .disabled(!(selected.map { library.canFloat($0) || library.floating == $0.id } ?? false))
        ScreenSizeMenu(library: library)
        Divider()
        SafeStartButton(library: library, machine: selected)
    }

    @ViewBuilder private var pictureItems: some View {
        Button("Copy Screenshot") { if let selected { library.copyScreenshot(of: selected.id, front: true) } }
            .keyboardShortcut("c", modifiers: [.command, .shift])
            .disabled(!running || !controls)
        TimedScreenshotButton(library: library, machine: selected)
        CopyTextButton(library: library, machine: selected)
        LiveScreenButton(library: library, machine: selected)
        Button("Save Screenshot…") { if let selected { library.saveScreenshot(of: selected.id, front: true) } }
            .keyboardShortcut("s", modifiers: [.command, .shift])
            .disabled(!running || !controls)
        if let selected, let take = Recordings.shared.active[selected.id], running {
            if selected.monitorCount > 1 {
                Button("Stop Recording Display \(take.display)") { library.stopRecording(of: selected.id) }
                // Shown dimmed: a machine films one monitor at a time.
                recordItems.disabled(true)
            } else {
                Button("Stop Recording") { library.stopRecording(of: selected.id) }
            }
        } else {
            recordItems.disabled(!running || !controls || paused)
        }
    }

    @ViewBuilder private var recordItems: some View {
        Button("Record the Screen…") {
            if let selected { library.startRecording(of: selected.id, sound: false, front: true) }
        }
        Button("Record the Screen with Sound…") {
            if let selected { library.startRecording(of: selected.id, sound: true, front: true) }
        }
    }

    /// The machine's disk, and the ways in over ssh. Nothing here turns the submenu itself off, which would take the
    /// shortcuts in it along.
    @ViewBuilder private var diskItems: some View {
        if let selected, DiskPassword.isNeeded(selected.disk) {
            Button("Change Disk Password…") { Task { await library.changePassword(selected) } }
                .disabled(!library.canChangePassword(selected))
        }
        Button("Show Disk in Finder") {
            if let selected {
                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: selected.disk)])
            }
        }
        .keyboardShortcut("r", modifiers: [.command, .shift])
        .disabled(selected == nil)
        Button("Copy ssh Command") { if let selected { library.copySSHCommand(of: selected) } }
            .help("Copy the command that signs in to the machine over ssh")
            .disabled(selected?.sshCommand() == nil)
        if let selected, selected.canForwardPorts, selected.sshPort == nil {
            Button("Set Up SSH…") {
                openWindow(id: "main")
                library.closePreview()
                library.page = .machine(selected.id)
                library.sshAsked = selected.id
            }
            .help("Forward a port of this Mac to the machine’s ssh server")
        } else {
            Button("Open ssh in Terminal") { if let selected { library.openSSH(of: selected) } }
                .help("Sign in to the machine over ssh, in Terminal")
                .disabled(!running || selected?.sshCommand() == nil)
        }
    }
}

/// What the sidebar is doing that a menu can ask for too.
@MainActor
@Observable
final class SidebarState {
    static let shared = SidebarState()
    /// The machine whose name is being typed in its row.
    var renaming: UUID?

    /// F2, which a key equivalent has no name for.
    static let f2 = KeyEquivalent(Character(UnicodeScalar(UInt32(NSF2FunctionKey))!))
}

/// One machine in the sidebar: its name and how it is, and the name as a field while it is being changed.
struct MachineRow: View {
    @Environment(Library.self) private var library
    let machine: Machine
    let state: MachineState
    private let sidebar = SidebarState.shared
    @State private var draft = ""
    @FocusState private var typing: Bool

    private var renaming: Bool { sidebar.renaming == machine.id }
    private var suspending: Bool { library.suspending.contains(machine.id) }
    private var icon: String { machine.template == true ? "doc.on.doc" : machine.symbolName }

    var body: some View {
        HStack {
            Label {
                VStack(alignment: .leading, spacing: 1) {
                    if renaming {
                        TextField("Name", text: $draft)
                            .textFieldStyle(.plain)
                            .focused($typing)
                            .accessibilityLabel("Name of \(machine.name)")
                            .onSubmit(finish)
                            .onExitCommand { sidebar.renaming = nil }
                            .onChange(of: typing) { _, now in if !now && renaming { finish() } }
                    } else {
                        Text(machine.name)
                    }
                    Text(state.said(suspending: suspending))
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
            } icon: {
                // The selected row draws its symbol itself, so that it can be read on the highlight.
                if let colour = machine.accentColour?.colour, library.page != .machine(machine.id) {
                    Image(systemName: icon).foregroundStyle(colour)
                } else {
                    Image(systemName: icon)
                }
            }
            Spacer()
            // A shape as well as a colour tells the states apart; the line under the name says them in words.
            switch suspending ? .suspended : state {
            case .running, .paused:
                Image(systemName: state == .paused ? "pause.fill" : "play.fill")
                    .font(.caption2)
                    .foregroundStyle(state == .paused ? .orange : .green)
                    .accessibilityHidden(true)
            case .suspended:
                Image(systemName: "moon.zzz.fill")
                    .font(.caption2)
                    .foregroundStyle(.indigo)
                    .accessibilityHidden(true)
            case .off, .template:
                EmptyView()
            }
        }
        // Not combined while the name is typed, which would hide the field.
        .accessibilityElement(children: renaming ? .contain : .combine)
        .help("\(machine.name), \(machine.system.rawValue) · \(state.said(suspending: suspending))")
        // Double-clicking a running machine brings its window forward; a single click only selects, as before.
        .simultaneousGesture(TapGesture(count: 2).onEnded {
            if library.running.contains(machine.id) { library.showWindow(of: machine.id) }
        })
        .onChange(of: sidebar.renaming, initial: true) { _, now in
            guard now == machine.id else { return }
            draft = machine.name
            // Once the field is in the row, which it is not yet.
            Task { @MainActor in typing = true }
        }
    }

    /// Keep what was typed, if it is a name, and put the row back.
    private func finish() {
        guard renaming else { return }
        library.rename(machine.id, to: draft)
        sidebar.renaming = nil
    }
}

/// What the View menu has of the app's own: the parts of the selected machine's page, and the command palette.
struct ViewMenuItems: View {
    let library: Library
    @Environment(\.openWindow) private var openWindow
    @AppStorage("machineTab") private var tab = MachineTab.general

    var body: some View {
        let parts = library.selected.map { MachineTab.tabs(for: $0) } ?? []
        // A machine without the part last looked at shows General, as its page does.
        let shown = parts.contains(tab) ? tab : .general
        ForEach(Array(MachineTab.allCases.enumerated()), id: \.element) { place, part in
            Toggle(part.title, isOn: Binding(get: { parts.contains(part) && shown == part }, set: { _ in
                openWindow(id: "main")
                tab = part
            }))
            .keyboardShortcut(KeyEquivalent(Character("\(place + 1)")))
            .disabled(!parts.contains(part))
        }
        Divider()
        Button("Command Palette…") {
            openWindow(id: "main")
            if library.showingPalette { library.closePalette() } else { library.openPalette() }
        }
        .keyboardShortcut("k")
    }
}

struct ContentView: View {
    @Environment(Library.self) private var library
    @Environment(Connections.self) private var connections
    @AppStorage(Settings.onboarded) private var onboarded = false
    /// Set by the welcome's last button. The form opens only once the welcome has gone, as one sheet after another.
    @State private var makeAfterWelcome = false
    @Environment(\.openWindow) private var openWindow
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// What is typed in the sidebar's search field, which the overview filters by too.
    private var query: String { library.machineQuery }

    private var filtering: Bool { !LibraryFilter.words(query).isEmpty }

    /// Whether the command palette or the large preview is up, with nothing of the window behind it to be reached.
    /// Said with `isEnabled`: `accessibilityHidden(false)` would bring out what the views inside keep hidden.
    private var covered: Bool { library.showingPalette || library.previewing != nil }

    private func state(of machine: Machine) -> MachineState {
        MachineState(running: library.running.contains(machine.id), paused: library.statuses[machine.id]?.paused == true,
                     suspended: library.isSuspended(machine), template: machine.template == true)
    }

    /// The heading of the machines, with how many there are, or how many of them the search leaves.
    private func machinesHeader(shown: Int) -> some View {
        HStack {
            Text("Machines")
            Spacer()
            Group {
                if filtering { Text("\(shown) of \(library.machines.count)") } else { Text("\(library.machines.count)") }
            }
            .monospacedDigit()
        }
        .accessibilityElement(children: .combine)
    }

    /// Return on a machine in the sidebar: the machine starts, or resumes, or its window comes forward.
    private func openSelected() -> KeyPress.Result {
        guard SidebarState.shared.renaming == nil, let machine = library.selected, machine.template != true,
              !library.busy.contains(machine.id) else { return .ignored }
        if library.running.contains(machine.id) {
            library.showWindow(of: machine.id)
        } else {
            library.start(machine)
        }
        return .handled
    }

    /// Space on a machine in the sidebar, as in the Finder. Not while something is being typed.
    private func previewSelected(among order: [UUID]) -> KeyPress.Result {
        guard SidebarState.shared.renaming == nil, !(NSApp?.keyWindow?.firstResponder is NSText),
              let machine = library.selected else { return .ignored }
        library.preview(machine.id, among: order)
        return .handled
    }

    private func renameSelected() -> KeyPress.Result {
        guard let machine = library.selected else { return .ignored }
        SidebarState.shared.renaming = machine.id
        return .handled
    }

    @ToolbarContentBuilder private var addToolbar: some ToolbarContent {
        ToolbarItem {
            Menu("Add a machine", systemImage: "plus") {
                Button("New Machine…") { library.creating = true }
                Button("Use an Existing Disk…") { library.adding = true }
            }
            // The dimming does not reach the glass of the toolbar, so what is on it is turned off as well.
            .disabled(covered)
            .accessibilityHidden(true, isEnabled: covered)
        }
        ToolbarItem(placement: .navigation) {
            Button("Mac Connections", systemImage: "wifi") { connections.shown.toggle() }
                .labelStyle(.titleAndIcon)
                // Before the popover, whose contents are not to be turned off with it.
                .disabled(covered)
                .help("The Mac’s Wi-Fi and Bluetooth, which running machines use")
                .accessibilityHint("Shows the Mac’s Wi-Fi and Bluetooth, which running machines use")
                .popover(isPresented: Bindable(connections).shown, arrowEdge: .bottom) { ConnectionsView() }
                .accessibilityHidden(true, isEnabled: covered)
        }
    }

    var body: some View {
        @Bindable var library = library
        let shown = LibraryFilter.filter(library.machines, query: query, state: state(of:))
        let pinned = shown.filter { $0.pinned == true }
        let others = shown.filter { $0.pinned != true }
        NavigationSplitView {
            List(selection: $library.page) {
                Label("All Machines", systemImage: "square.grid.2x2").tag(Page.overview)
                HStack {
                    Label("Get an Installer", systemImage: "arrow.down.circle")
                    Spacer(minLength: 4)
                    if let overall = library.downloads.overall { DownloadIndicator(overall: overall) }
                }
                .accessibilityElement(children: .combine)
                .tag(Page.installers)
                if !pinned.isEmpty {
                    Section("Pinned") {
                        ForEach(pinned) { machine in
                            MachineRow(machine: machine, state: state(of: machine))
                                .tag(Page.machine(machine.id))
                                .contextMenu { MachineMenu(machine: machine) }
                        }
                    }
                }
                Section {
                    if filtering && shown.isEmpty {
                        Text("No machines match “\(query.trimmingCharacters(in: .whitespacesAndNewlines))”")
                            .foregroundStyle(.secondary)
                            .selectionDisabled()
                    }
                    ForEach(others) { machine in
                        MachineRow(machine: machine, state: state(of: machine))
                            .tag(Page.machine(machine.id))
                            .contextMenu { MachineMenu(machine: machine) }
                    }
                    // The places in a list that is cut short are not those of the whole one.
                    .onMove(perform: filtering ? nil : { library.moveUnpinned($0, to: $1) })
                } header: {
                    machinesHeader(shown: shown.count)
                }
            }
            // Under the search field, which keeps its own spaces.
            .onKeyPress(.space) { previewSelected(among: (pinned + others).map(\.id)) }
            .searchable(text: $library.machineQuery, placement: .sidebar, prompt: "Search machines")
            // Both lists, so that a pinned row travels from one to the other.
            .animation(.moves(still: reduceMotion), value: [pinned.map(\.id), others.map(\.id)])
            .onKeyPress(.return) { openSelected() }
            .onKeyPress(SidebarState.f2) { renameSelected() }
            .onDeleteCommand {
                if let selected = library.selected, !library.running.contains(selected.id) {
                    library.removing = selected
                }
            }
            .accessibilityHidden(true, isEnabled: covered)
            .navigationSplitViewColumnWidth(min: 190, ideal: 220)
            .toolbar { addToolbar }
        } detail: {
            Group {
            switch library.page {
            case .machine(let id):
                if let machine = library.machines.first(where: { $0.id == id }) {
                    MachineView(machine: machine).id(id)
                } else {
                    OverviewView()
                }
            case .overview, nil: OverviewView()
            case .installers: InstallersView()
            }
            }
            .id(library.page)
            .transition(.moving(.rise, still: reduceMotion))
            .animation(.moves(still: reduceMotion), value: library.page)
            .accessibilityHidden(true, isEnabled: covered)
        }
        .onAppear {
            library.showMainWindow = { openWindow(id: "main") }; library.showStorage = { openWindow(id: "storage") }
            // With no machine yet, All Machines says how to get one.
            library.page = library.page ?? library.lastPage ?? .overview
            if !onboarded { library.welcoming = true }
        }
        .overlay(alignment: .bottom) { WorkingNotes() }
        // Each over its own dimming, which only fades. Neither takes a click once it has begun to leave.
        .overlay {
            ZStack {
                if library.previewing != nil {
                    Scrim(shade: 0.35) { library.closePreview() }.transition(.opacity)
                }
                if let preview = library.previewing {
                    LargePreview(preview: preview)
                        .transition(.moving(.opacity.combined(with: .scale(scale: 0.96)), still: reduceMotion))
                        .zIndex(1)
                }
            }
            .allowsHitTesting(library.previewing != nil)
            .animation(reduceMotion ? .fade : .flow, value: library.previewing == nil)
        }
        .overlay {
            ZStack {
                if library.showingPalette {
                    // Over the toolbar too, so that the whole window steps back.
                    Scrim(shade: 0.12) { library.closePalette() }.transition(.opacity)
                }
                if library.showingPalette {
                    CommandPalette()
                        .transition(.moving(.opacity.combined(with: .scale(scale: 0.97, anchor: .top)),
                                            still: reduceMotion))
                        .zIndex(1)
                }
            }
            .allowsHitTesting(library.showingPalette)
            .animation(reduceMotion ? .fade : .flow, value: library.showingPalette)
        }
        .sheet(isPresented: $library.welcoming, onDismiss: {
            // Also for an image opened while the welcome was up and not taken by it.
            if makeAfterWelcome || library.openedImage != nil {
                makeAfterWelcome = false
                library.creating = true
            }
        }) {
            OnboardingView(onMake: { makeAfterWelcome = true })
        }
        .dropDestination(for: URL.self) { urls, _ in
            library.accept(urls)
        }
        .confirmationDialog(
            "Try “\(library.trying?.lastPathComponent ?? "")” in a throwaway machine?",
            isPresented: Binding(get: { library.trying != nil }, set: { if !$0 { library.trying = nil } }),
            presenting: library.trying
        ) { image in
            Button("Try It in a Throwaway Machine") { Task { await library.tryOut(image) } }
            if image.pathExtension.lowercased() == "iso" {
                Button("Make a Machine to Keep") { library.keep(installer: image) }
            } else {
                Button("Use It as a Machine’s Disk") { library.use(disk: image) }
            }
            if IntelImage.looks(like: image.lastPathComponent) {
                Button("Get an ARM64 Installer") {
                    library.getARM64Installer(for: .guess(from: image.lastPathComponent))
                }
            }
        } message: { image in
            let iso = image.pathExtension.lowercased() == "iso"
            let intel = IntelImage.looks(like: image.lastPathComponent) ? IntelImage.warning + " " : ""
            // What the two kinds of image have in common is said once.
            Text(verbatim: intel) + (iso ? Text("A throwaway machine starts with an empty disk and this image in its drive.")
                 : Text("A throwaway machine starts with an empty disk and a copy of this image in its drive."))
                + Text(" ")
                + Text("It can use the network. When it powers off, it is deleted with everything done in it.")
                + Text(" ")
                + (iso ? Text("Your file is not changed.") : Text("Used as a disk instead, the file itself is written to."))
        }
        .fileImporter(
            isPresented: $library.adding,
            allowedContentTypes: [.data, .diskImage] + ForeignBundle.contentTypes
        ) { result in
            guard case .success(let url) = result else { return }
            if ForeignBundle.looks(like: url) {
                Task { if let id = await library.importBundle(url) { library.page = .machine(id) } }
            } else if url.pathExtension.lowercased() == "notvm" {
                Task { if let id = await library.importMachine(from: url) { library.page = .machine(id) } }
            } else {
                library.use(disk: url)
            }
        }
        .sheet(isPresented: $library.creating) {
            NewMachineView { library.page = .machine($0) }
        }
        .sheet(item: $library.reporting) { ReportView(request: $0) }
        .modifier(Warnings())
        .modifier(UpdatePrompts())
        .modifier(SpokenChanges())
        .roundControls()
    }
}

/// The questions asked before something is lost, and what went wrong when something did.
struct Warnings: ViewModifier {
    @Environment(Library.self) private var library

    /// What the question before taking a machine off the list says will happen to its disks.
    static func removalMessage(of machine: Machine, in library: Library) -> String {
        guard library.owns(machine) else { return String(localized: "The disk image stays where it is.") }
        let kept = String(localized:
            "A kept disk still takes up space on this Mac. A disk moved to the Trash can be put back until you empty it.")
        return library.trashesSecondDisk(of: machine)
            ? kept + " " + String(localized: "Its second disk goes to the Trash too.") : kept
    }

    /// The machine whose power is being asked about.
    private var stopping: Machine? { library.machines.first { $0.id == library.stopping } }

    private var restartTitle: String {
        guard let asked = library.restartAsked,
              let name = library.machines.first(where: { $0.id == asked.machine })?.name else { return "" }
        return asked.snapshot ? String(localized: "Shut down “\(name)”, take a snapshot and start it again?")
            : String(localized: "Restart “\(name)”?")
    }

    /// Take it off the list, and for a few seconds offer to put it back.
    private func removeWithUndo(_ machine: Machine) {
        guard let removed = library.removeKeepingDisk(machine.id) else { return }
        Notices.shared.offerUndo(of: removed, in: library)
    }

    func body(content: Content) -> some View {
        content
            .confirmationDialog(
                "Remove “\(library.removing?.name ?? "")” from the list?",
                isPresented: Binding(get: { library.removing != nil }, set: { if !$0 { library.removing = nil } }),
                presenting: library.removing
            ) { machine in
                if library.owns(machine) {
                    Button("Remove and Keep Disk") { removeWithUndo(machine) }
                    Button("Remove and Move Disk to Trash", role: .destructive) { library.remove(machine.id, trash: true) }
                } else {
                    Button("Remove") { removeWithUndo(machine) }
                }
            } message: { machine in
                Text(Self.removalMessage(of: machine, in: library))
            }
            .confirmationDialog(
                "Force stop “\(stopping?.name ?? "")”?",
                isPresented: Binding(get: { library.stopping != nil }, set: { if !$0 { library.stopping = nil } }),
                presenting: library.stopping
            ) { id in
                Button("Force Stop", role: .destructive) { library.forceStop(id) }
            } message: { _ in
                Text(stopping?.lostByCuttingPower ?? "")
            }
            .confirmationDialog(
                restartTitle,
                isPresented: Binding(get: { library.restartAsked != nil }, set: { if !$0 { library.restartAsked = nil } }),
                presenting: library.restartAsked
            ) { asked in
                Button(asked.snapshot ? "Shut Down and Take Snapshot" : "Restart") {
                    library.restart(asked.machine, snapshot: asked.snapshot)
                }
            } message: { asked in
                Text(asked.snapshot
                    ? "The system inside is asked to shut down, as by its power button. The snapshot is taken while the machine is off, and then it is started again. Save your work first."
                    : "The system inside is asked to shut down, as by its power button, and the machine is started again once it has. Save your work first.")
            }
            .alert(library.problemTitle ?? String(localized: "Something went wrong"),
                   isPresented: Binding(get: { library.problem != nil }, set: { if !$0 { library.problem = nil } })) {
                problemActions(library)
            } message: {
                Text(library.problem ?? "")
            }
    }
}

/// What takes a while and has no page to show it on, at the foot of the window.
struct WorkingNotes: View {
    /// One thing under way. Told apart by what it says and which of those saying it this is, not by its place in the
    /// list, so that the one that finishes is the one that leaves.
    struct Working: Hashable {
        let message: String
        let number: Int
    }

    static func keyed(_ messages: [String]) -> [Working] {
        var said: [String: Int] = [:]
        return messages.map { message in
            said[message, default: 0] += 1
            return Working(message: message, number: said[message, default: 1])
        }
    }

    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var still
    private let notices = Notices.shared
    @Namespace private var glass

    var body: some View {
        // Closer than the stack spaces them, so that the capsules do not run into one another.
        GlassEffectContainer(spacing: 4) {
            VStack(spacing: 8) {
                ForEach(notices.items) { notice in
                    NoticeRow(notice: notice)
                        .glassEffectID(notice.id, in: glass)
                        .glassEffectTransition(still ? .identity : .materialize)
                        .transition(.moving(.opacity, still: still))
                        .onAppear { AccessibilityNotification.Announcement(notice.spoken).post() }
                }

                let saving = library.suspendingAllAt.map { [String(localized: "Suspending “\($0)”…")] } ?? []
                ForEach(Self.keyed(library.working + saving), id: \.self) { note in
                    HStack(spacing: 10) {
                        ProgressView().controlSize(.small)
                        Text(note.message).lineLimit(1).truncationMode(.middle)
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 9)
                    .floatingGlass(Capsule(style: .circular))
                    .accessibilityElement(children: .combine)
                    .glassEffectID(note, in: glass)
                    .glassEffectTransition(still ? .identity : .materialize)
                    .transition(.moving(.opacity, still: still))
                }
            }
        }
        .padding(.horizontal, 40)
        .padding(.bottom, 20)
        .animation(.moves(still: still), value: library.working)
        .animation(.moves(still: still), value: library.suspendingAllAt)
        .animation(.moves(still: still), value: notices.items.map(\.id))
    }
}

/// Where the machines would be while there are none: the ways there are to get one.
struct NoMachines: View {
    @Environment(Library.self) private var library

    var body: some View {
        ContentUnavailableView {
            Label("No Machines", systemImage: "desktopcomputer")
        } description: {
            Text("Make a new machine, or drop a disk image or an installer here.")
        } actions: {
            // Two rows, as the four do not fit on one in the smallest window. One of them is blue: setup to go on with,
            // or else a new machine.
            let next = OnboardingView.continuing(system: library.preferredSystem, installerID: library.preferredInstaller)
            VStack(spacing: 12) {
                if let next {
                    Button(next) { library.creating = true }
                        .actionButton(.prominent)
                }
                GlassEffectContainer(spacing: 8) {
                    HStack(spacing: 8) {
                        Button("New Machine…") { library.creating = true }
                            .actionButton(next == nil ? .prominent : .glass)
                        Button("Use an Existing Disk…") { library.adding = true }
                            .actionButton(.glass)
                        // No ellipsis: it only goes to the page.
                        Button("Get an Installer") { library.page = .installers }
                            .actionButton(.glass)
                    }
                    // At their words' width: the space offered here is narrower, and would cut them.
                    .fixedSize()
                }
            }
            .controlSize(.large)
        }
    }
}

/// What a machine's row in the sidebar offers when it is right-clicked.
struct MachineMenu: View {
    @Environment(Library.self) private var library
    let machine: Machine

    var body: some View {
        let running = library.running.contains(machine.id)
        let busy = library.busy.contains(machine.id)
        let suspending = library.suspending.contains(machine.id)
        if running {
            Button("Show Window") { library.showWindow(of: machine.id) }
                .help("Bring the machine’s window to the front")
            if machine.hasControls {
                Button(library.statuses[machine.id]?.paused == true ? "Resume" : "Pause") {
                    library.togglePause(machine.id)
                }
                .help("Freeze the machine where it is, or let it go on")
                .disabled(suspending)
            }
            Button("Shut Down") { library.shutDown(machine.id) }
                .help("Ask the machine to turn itself off")
                .disabled(suspending)
            if library.offersRestart(machine) {
                Button("Restart…") { library.restartAsked = Restart.Request(machine: machine.id) }
                    .help("Shut the machine down, then start it again")
                    .disabled(!library.canRestart(machine))
            }
            if machine.hasControls {
                Button("Suspend") { library.suspend(machine.id) }
                    .help("Save the machine as it is and stop it, to go on from there next time")
                    .disabled(machine.disposable == true || suspending)
            }
            Button("Force Stop…") { library.stopping = machine.id }
                .help("Cut the machine’s power, which loses what it has not saved")
        } else if machine.template == true {
            Button("New Machine from Template") {
                Task { await library.duplicateAnnounced(machine) }
            }
            .help("Make a machine of your own from this template")
            .disabled(busy)
        } else {
            Button(library.isSuspended(machine) ? "Resume" : "Start") { library.start(machine) }
                .help(library.isSuspended(machine) ? "Go on from where the machine was suspended" : "Turn the machine on")
                .disabled(busy)
        }
        Button("Quick Look") { library.preview(machine.id) }
            .help("A large look at the machine’s screen")
        Divider()
        Button(machine.pinned == true ? "Unpin" : "Pin") { library.togglePinned(machine.id) }
            .help(machine.pinned == true ? "Stop listing the machine first" : "List the machine first, here, in All Machines and in the menu bar")
        Button("Rename") { SidebarState.shared.renaming = machine.id }
            .help("Change the machine’s name here in the list")
        // As dragging does, for the keyboard and VoiceOver. Not in a list that is cut short by a search.
        if machine.pinned != true && LibraryFilter.words(library.machineQuery).isEmpty {
            Button("Move Up") { library.move(machine.id, by: -1) }
                .help("Move the machine up in the list")
                .disabled(!library.canMove(machine.id, by: -1))
            Button("Move Down") { library.move(machine.id, by: 1) }
                .help("Move the machine down in the list")
                .disabled(!library.canMove(machine.id, by: 1))
        }
        // A template is duplicated by making a machine from it, which is offered above.
        if machine.template != true {
            Button("Duplicate") {
                Task { await library.duplicateAnnounced(machine) }
            }
            .help("Make another machine with a copy of this one’s disk")
            .disabled(running || busy)
        }
        SettingsCopyButtons(library: library, machine: machine)
        if machine.hasControls {
            Button("Take Snapshot") { Task { await library.takeSnapshotAnnounced(of: machine) } }
                .help("Keep the disk as it is now, to go back to")
                .disabled(running || busy)
        }
        Button("Export…") { library.exportWithPanel(machine) }
            .help("Save the machine as one file, which notvm on another Mac can open")
            .disabled(running || busy)
        Divider()
        if DiskPassword.isNeeded(machine.disk) {
            Button("Change Disk Password…") { Task { await library.changePassword(machine) } }
                .disabled(!library.canChangePassword(machine))
        }
        Button("Show Disk in Finder") {
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: machine.disk)])
        }
        .help("Show the machine’s disk file in the Finder")
        if machine.sshCommand() != nil {
            Button("Copy ssh Command") { library.copySSHCommand(of: machine) }
                .help("Copy the command that signs in to the machine over ssh")
        }
        ReportMachineButton(library: library, machine: machine.id)
        Divider()
        Button("Remove…", role: .destructive) { library.removing = machine }
            .help("Take the machine off the list")
            .disabled(running || busy)
    }
}

func symbol(_ system: Machine.System) -> String {
    switch system {
    case .windows: "macwindow"
    case .macos: "apple.logo"
    case .linux: "terminal"
    case .custom: "cpu"
    }
}
