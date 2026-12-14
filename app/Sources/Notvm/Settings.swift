import ServiceManagement
import SwiftUI

/// The names under which the app keeps its own settings.
enum Settings {
    static let menuBar = "showInMenuBar"
    static let keepAwake = "keepAwake"
    static let page = "page"
    static let cpus = "newMachineCPUs"
    static let memory = "newMachineMemory"
    static let disk = "newMachineDisk"
    /// The laptop new Linux and Windows machines pass for: an id from `Model.all`, or empty for notvm's own ThinkPad.
    static let model = "newMachineModel"
    /// The debug log, for every machine.
    static let debugLog = "debugLog"

    /// What a new machine gets: what was chosen, or what suits this Mac.
    static var newCPUs: Int { chosen(cpus, or: Machine.defaultCPUs, in: 1...ProcessInfo.processInfo.processorCount) }
    static var newMemory: Int { chosen(memory, or: Machine.defaultMemoryGB, in: 2...max(2, Machine.mostMemoryGB)) }
    static var newDisk: Int { chosen(disk, or: 64, in: 16...1024) }
    /// The laptop a new machine passes for, or nil for the ThinkPad that every machine is without being told.
    static var newModel: String? { knownModel(UserDefaults.standard.string(forKey: model)) }

    /// The id itself when it is one of `Model.all`. An id from an older or newer version of the app reads as nil, so
    /// that a machine is never given names the app cannot write out.
    static func knownModel(_ id: String?) -> String? {
        Model.all.contains { $0.id == id } ? id : nil
    }

    private static func chosen(_ key: String, or usual: Int, in range: ClosedRange<Int>) -> Int {
        let value = UserDefaults.standard.integer(forKey: key)
        // Zero is what a setting never made reads as.
        return value == 0 ? usual : min(max(value, range.lowerBound), range.upperBound)
    }
}

struct SettingsView: View {
    @Environment(Library.self) private var library
    @Environment(\.openWindow) private var openWindow
    @AppStorage(Settings.menuBar) private var menuBar = true
    @AppStorage(Immersion.commandAsControl) private var commandAsControl = false
    @AppStorage(Settings.keepAwake) private var keepAwake = false
    @AppStorage(Settings.notify) private var notify = true
    @AppStorage(Settings.cpus) private var cpus = 0
    @AppStorage(Settings.memory) private var memory = 0
    @AppStorage(Settings.disk) private var disk = 0
    @AppStorage(Settings.model) private var model = ""
    @State private var atLogin = SMAppService.mainApp.status
    @State private var loginProblem: String?
    var tallest = NoTallerThan.screen

    var body: some View {
        NoTallerThan(most: tallest) { form }
    }

    private var form: some View {
        Form {
            Section("New machines") {
                Stepper(value: shown($cpus, Settings.newCPUs), in: 1...ProcessInfo.processInfo.processorCount) {
                    LabeledContent("Processor cores", value: "\(Settings.newCPUs)")
                }
                Stepper(value: shown($memory, Settings.newMemory), in: 2...max(2, Machine.mostMemoryGB), step: 2) {
                    LabeledContent("Memory", value: "\(Settings.newMemory) GB")
                }
                Stepper(value: shown($disk, Settings.newDisk), in: 16...1024, step: 16) {
                    LabeledContent("Disk size", value: "\(Settings.newDisk) GB")
                }
                // The same choices as a machine's Names, which can change it for any one machine later.
                Picker("Laptop model", selection: $model) {
                    Text("ThinkPad X1 Carbon").tag("")
                    ForEach(Model.all) { Text($0.id).tag($0.id) }
                }
            }
            Toggle("Open notvm when you log in", isOn: openAtLogin)
            if atLogin == .requiresApproval {
                Text("Allow notvm under Login Items in System Settings.").font(.callout).foregroundStyle(.secondary)
            }
            if let loginProblem {
                Text(loginProblem).font(.callout).foregroundStyle(.red)
            }
            Toggle("Show machines in the menu bar", isOn: $menuBar)
            Toggle("Keep the Mac awake while a machine runs", isOn: $keepAwake)
            Toggle("Tell me when a machine stops", isOn: $notify)
            Button("Show the Welcome Again") {
                // The welcome is a sheet on the main window, so there has to be one for it to open on.
                openWindow(id: "main")
                library.welcoming = true
            }
            Section {
                Toggle("Command key acts as Control", isOn: $commandAsControl)
            } footer: {
                Text(
                    "Command-C, Command-V and other shortcuts then work in Linux and Windows as they do on the Mac, and "
                        + "the Control key becomes the Windows or Super key. Applies the next time a machine starts.")
            }
            ImmersiveSettings()
            HelpSettings()
        }
        .formStyle(.grouped)
        .frame(width: 440)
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

    /// The stored number, read as what a new machine would get while none has been chosen.
    private func shown(_ stored: Binding<Int>, _ value: Int) -> Binding<Int> {
        Binding { stored.wrappedValue == 0 ? value : stored.wrappedValue } set: { stored.wrappedValue = $0 }
    }
}
