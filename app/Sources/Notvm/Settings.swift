import ServiceManagement
import SwiftUI

/// The names under which the app keeps its own settings.
enum Settings {
    static let menuBar = "showInMenuBar"
    static let startInMenuBar = "startInMenuBar"
    /// Whether notvm starts again what was running when it was quit. Off until turned on.
    static let startAgain = "startAgainWhatWasRunning"
    static let keepAwake = "keepAwake"
    /// Whether that holds only while the Mac is plugged in. Off until turned on.
    static let keepAwakePluggedIn = "keepAwakeOnlyPluggedIn"
    static let page = "page"
    /// The tab of the settings window last looked at.
    static let pane = "settingsPane"
    static let cpus = "newMachineCPUs"
    static let memory = "newMachineMemory"
    static let disk = "newMachineDisk"
    /// The laptop new Linux and Windows machines pass for: an id from `Model.all`, or empty for notvm's own ThinkPad.
    static let model = "newMachineModel"
    /// The debug log, for every machine.
    static let debugLog = "debugLog"
    /// Whether a notvm:// link may start, stop or pause a machine without asking. Off until the person turns it on.
    static let allowLinks = "allowLinksToControlMachines"
    /// Whether a snapshot is taken before one is restored or a disk made bigger (on unless turned off), and how many of
    /// each kind of the app's own snapshots are kept.
    static let autoSnapshots = "snapshotBeforeRisk"
    static let autoSnapshotsKept = "autoSnapshotsKept"
    /// How often machines that are off are snapshotted: never, daily or weekly. Never until it is chosen.
    static let scheduledSnapshots = "scheduledSnapshots"
    /// How a machine's snapshots are shown: as a list or a timeline.
    static let snapshotLayout = "snapshotLayout"
    /// Whether machines keep to the efficiency cores while the Mac runs hot or is in Low Power Mode. On until turned off.
    static let easeOff = "easeOffUnderPressure"
    /// The shortcut that shows notvm from any app, as `Shortcut` writes one. None until one is recorded.
    static let showShortcut = "showShortcut"

    /// What a new machine gets: what was chosen, or what suits this Mac.
    static var newCPUs: Int { chosen(cpus, or: Machine.defaultCPUs, in: 1...ProcessInfo.processInfo.processorCount) }
    static var newMemory: Int { chosen(memory, or: Machine.defaultMemoryGB, in: 2...max(2, Machine.mostMemoryGB)) }
    static var newDisk: Int { newDisk(in: .app) }
    /// 500 GB is what every machine had in truth before the size picked was the size given, and takes no room.
    static func newDisk(in defaults: UserDefaults) -> Int { chosen(disk, or: 500, in: 16...1024, from: defaults) }
    /// What a new machine passing for `model` gets: an Arm laptop's own number of cores and memory, cut to what this
    /// Mac has, unless a number was chosen in the settings. Any other laptop gets what suits this Mac, as always.
    static func newSize(for model: String?) -> (cpus: Int, memoryGB: Int) {
        guard let laptop = Model.named(model), laptop.preset != nil else { return (newCPUs, newMemory) }
        let cores = UserDefaults.app.integer(forKey: cpus) == 0
            ? min(laptop.cpus, ProcessInfo.processInfo.processorCount) : newCPUs
        let memory = UserDefaults.app.integer(forKey: Settings.memory) == 0
            ? min(laptop.memoryGB, max(Machine.mostMemoryGB, 2)) : newMemory
        return (cores, memory)
    }

    /// The laptop a new machine passes for, or nil for the ThinkPad that every machine is without being told.
    static var newModel: String? { knownModel(UserDefaults.app.string(forKey: model)) }

    /// The id itself when it is one of `Model.all`. An id from an older or newer version of the app reads as nil, so
    /// that a machine is never given names the app cannot write out.
    static func knownModel(_ id: String?) -> String? {
        Model.all.contains { $0.id == id } ? id : nil
    }

    /// The settings a person makes, which Reset All Settings puts back. Not where the app last was (the page, the tab),
    /// that the welcome has been seen, or what is kept for the updates: those are not choices made in the settings.
    static var resettable: [String] {
        [menuBar, startInMenuBar, startAgain, keepAwake, keepAwakePluggedIn, notify, allowLinks, easeOff, cpus, memory, disk, model,
         debugLog, autoSnapshots, autoSnapshotsKept, scheduledSnapshots, snapshotLayout, Immersion.commandAsControl,
         CommandKey.setting, Immersion.display, Immersion.fillNotch, showShortcut]
    }

    /// Forget what was chosen under `resettable`, so each reads as it did before anything was.
    static func reset(in defaults: UserDefaults = .app) {
        for key in resettable { defaults.removeObject(forKey: key) }
    }

    private static func chosen(
        _ key: String, or usual: Int, in range: ClosedRange<Int>, from defaults: UserDefaults = .app
    ) -> Int {
        let value = defaults.integer(forKey: key)
        // Zero is what a setting never made reads as.
        return value == 0 ? usual : min(max(value, range.lowerBound), range.upperBound)
    }
}

struct SettingsView: View {
    /// The tabs of the window, the one last looked at first. Not called Tab, which SwiftUI takes.
    enum Pane: String {
        case general, newMachines, keyboard
    }

    @AppStorage(Settings.pane) private var pane = Pane.general
    @Environment(Library.self) private var library
    @Environment(\.openWindow) private var openWindow
    @AppStorage(Settings.menuBar) private var menuBar = true
    @AppStorage(Settings.startInMenuBar) private var startInMenuBar = false
    @AppStorage(Immersion.commandAsControl) private var commandAsControl = false
    @AppStorage(CommandKey.setting) private var commandKey = ""
    @AppStorage(Settings.keepAwake) private var keepAwake = false
    @AppStorage(Settings.keepAwakePluggedIn) private var keepAwakePluggedIn = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage(Settings.notify) private var notify = true
    @AppStorage(Settings.allowLinks) private var allowLinks = false
    @AppStorage(Settings.easeOff) private var easeOff = true
    @AppStorage(Settings.cpus) private var cpus = 0
    @AppStorage(Settings.memory) private var memory = 0
    @AppStorage(Settings.disk) private var disk = 0
    @AppStorage(Settings.model) private var model = ""
    @State private var atLogin = SMAppService.mainApp.status
    @State private var loginProblem: String?
    @State private var resetting = false
    /// How tall each tab's content is, once seen.
    @State private var heights: [Pane: CGFloat] = [:]

    var body: some View {
        // Tabs, and a form that scrolls, so that the window is never taller than a screen.
        TabView(selection: $pane) {
            Tab("General", systemImage: "gearshape", value: Pane.general) {
                page(.general) { general }
            }
            Tab("New Machines", systemImage: "plus.square", value: Pane.newMachines) {
                page(.newMachines) { newMachines }
            }
            Tab("Keyboard", systemImage: "keyboard", value: Pane.keyboard) {
                page(.keyboard) { keyboard }
            }
        }
        .confirmationDialog("Reset all settings?", isPresented: $resetting) {
            Button("Reset All Settings", role: .destructive) { Settings.reset() }
        } message: {
            Text("Every choice in Settings goes back to its usual value. Opening at login and the update checks stay as they are. Your machines, snapshots and downloads are not changed.")
        }
        .roundControls()
    }

    /// A tab: a window as tall as what is on it, up to a most, beyond which it scrolls.
    private func page(_ pane: Pane, @ViewBuilder _ content: () -> some View) -> some View {
        ScrollView {
            Form(content: content)
                .formStyle(.grouped)
                // The form's own scrolling is off, so that it is as tall as all it holds, which is then measured.
                .scrollDisabled(true)
                .fixedSize(horizontal: false, vertical: true)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { heights[pane] = $0 }
        }
        .frame(width: 480, height: min(heights[pane] ?? Self.tallest, Self.tallest))
    }

    private static let tallest: CGFloat = 600

    @ViewBuilder private var general: some View {
        Section {
            Toggle("Open notvm when you log in", isOn: openAtLogin)
            if atLogin == .requiresApproval {
                Text("Allow notvm under Login Items in System Settings.").font(.callout).foregroundStyle(.secondary)
            }
            if let loginProblem {
                WarningLabel(text: loginProblem, failed: true).font(.callout)
            }
            Toggle(isOn: $startInMenuBar) {
                Text("Start in the menu bar")
                Text("No window opens when notvm starts at login. Needs the menu bar item.")
            }
            .disabled(!menuBar)
            Toggle("Show machines in the menu bar", isOn: $menuBar)
            StartAgainToggle()
        } header: {
            Text("Startup")
        } footer: {
            Text("Machines set to start when notvm opens then start with the Mac.")
        }
        Section {
            Toggle("Keep the Mac awake while a machine runs", isOn: $keepAwake)
            // Not there for those who let the Mac sleep as it likes.
            if keepAwake { Toggle("Only when plugged in", isOn: $keepAwakePluggedIn) }
            Toggle("Tell me when a machine stops or a download ends", isOn: $notify)
            Toggle("Ease machines off when the Mac is hot or in Low Power Mode", isOn: $easeOff)
        } header: {
            Text("While machines run")
        } footer: {
            Text(whileRunningNote)
        }
        .animation(.moves(still: reduceMotion), value: keepAwake)
        Section {
            Toggle("Allow links to control machines", isOn: $allowLinks)
        } header: {
            Text("Links")
        } footer: {
            Text("Links that start, pause or shut down a machine, from a web page or `notvm run`, are otherwise asked about.")
        }
        Section {
            Button("Show the Welcome Again") {
                // The welcome is a sheet on the main window, so there has to be one for it to open on.
                openWindow(id: "main")
                library.welcoming = true
            }
        } header: {
            Text("Welcome")
        }
        SnapshotSettings()
        HelpSettings()
        UpdateSettings()
        Section {
            Button("Reset All Settings…", role: .destructive) { resetting = true }
        } footer: {
            Text("Puts every choice in Settings back as it was when notvm was new. Your machines, snapshots and downloads are not changed.")
        }
    }

    @ViewBuilder private var newMachines: some View {
        Section {
            ValueStepper(title: "Processor cores", shown: "\(Settings.newCPUs)", value: shown($cpus, Settings.newCPUs),
                         range: 1...ProcessInfo.processInfo.processorCount)
            ValueStepper(title: "Memory", shown: "\(Settings.newMemory) GB", value: shown($memory, Settings.newMemory),
                         range: 2...max(2, Machine.mostMemoryGB), step: 2)
            ValueStepper(title: "Disk size", shown: "\(Settings.newDisk) GB",
                         value: choice(shown($disk, Settings.newDisk)),
                         range: DiskChoice.all)
        } header: {
            Text("Size")
        } footer: {
            Text("What a new machine gets. The New Machine sheet can change it for one machine, and a machine’s own page can change it later.")
        }
        Section {
            // The same choices as a machine's page has, which can change it for any one machine later.
            Picker("Laptop model", selection: knownModel) {
                Text("ThinkPad X1 Carbon").tag("")
                ForEach(Model.all) { Text($0.id).tag($0.id) }
            }
        } header: {
            Text("Identity")
        } footer: {
            Text("The laptop that new Linux and Windows machines say they are.")
        }
    }

    @ViewBuilder private var keyboard: some View {
        ShowShortcutSettings()
        Section {
            Picker("Command key", selection: chosenCommandKey) {
                ForEach(CommandKey.allCases) { Text($0.title).tag($0) }
            }
            .onChange(of: chosenCommandKey.wrappedValue) { _, way in library.tellCommandKey(way) }
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                Text(chosenCommandKey.wrappedValue.explanation)
                Text("Command-V types the Mac’s clipboard, except in immersive mode. Running machines change at once. Immersive mode is set up for each machine, on its Display page.")
            }
        }
    }

    private var chosenCommandKey: Binding<CommandKey> {
        Binding { CommandKey.chosen(commandKey, switchedToControl: commandAsControl) }
            set: { commandKey = $0.rawValue }
    }

    /// What the switches for running machines do. The second sentence is true only with both of the first two on.
    private var whileRunningNote: String {
        [String(localized: "Keeping the Mac awake lets a long job finish."),
         keepAwake && keepAwakePluggedIn ? String(localized: "On its battery the Mac then sleeps as usual.") : nil,
         String(localized: "A notification that a machine has stopped, or that a download has finished or failed, comes only while you are in another app. Easing off keeps machines to the efficiency cores while the Mac is hot or saving power, so it cools down and the battery lasts.")]
            .compactMap { $0 }.joined(separator: " ")
    }

    /// Whether macOS opens the app at login. Machines set to start when notvm opens then start with the Mac.
    private var openAtLogin: Binding<Bool> {
        Binding { atLogin == .enabled || atLogin == .requiresApproval } set: { on in
            do {
                if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
                loginProblem = nil
            } catch {
                loginProblem = error.localizedDescription
            }
            atLogin = SMAppService.mainApp.status
        }
    }

    /// The stored laptop, or none (the ThinkPad) when what is stored is not one this version knows, so that the picker
    /// always has something chosen.
    private var knownModel: Binding<String> {
        Binding { Settings.knownModel(model) ?? "" } set: { model = $0 }
    }

    /// The stored number, read as what a new machine would get while none has been chosen.
    private func shown(_ stored: Binding<Int>, _ value: Int) -> Binding<Int> {
        Binding { stored.wrappedValue == 0 ? value : stored.wrappedValue } set: { stored.wrappedValue = $0 }
    }

    private func choice(_ gigabytes: Binding<Int>) -> Binding<DiskChoice> {
        Binding { DiskChoice(gigabytes: gigabytes.wrappedValue) } set: { gigabytes.wrappedValue = $0.gigabytes }
    }
}
