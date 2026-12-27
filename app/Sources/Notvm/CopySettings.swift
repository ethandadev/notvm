import AppKit
import SwiftUI

/// One choice of a machine's that Copy Settings takes along. What is not in `all` never travels: not the name, the
/// disk or the system, nor notes, tags, ports, addresses, identity, passwords or hiding that it is virtual.
struct CopiedSetting {
    let id: String
    /// As the machine's page calls it.
    let title: String
    /// Whether a machine has this choice at all.
    var has: (Machine) -> Bool = { _ in true }
    /// The value, in words. Two machines differ in a setting when these do.
    let shown: (Machine) -> String
    let put: (_ from: Machine, _ to: inout Machine) -> Void
    /// Whether this Mac, and the machine it goes to, can take the value. What is on the clipboard is not believed.
    var fits: (_ from: Machine, _ to: Machine) -> Bool = { _, _ in true }

    private static func word(_ on: Bool) -> String { on ? String(localized: "On") : String(localized: "Off") }

    /// An on or off that is not there while it is off.
    private static func flag(_ id: String, _ title: String, _ path: WritableKeyPath<Machine, Bool?>,
                             has: @escaping (Machine) -> Bool = { _ in true }) -> CopiedSetting {
        CopiedSetting(id: id, title: title, has: has, shown: { word($0[keyPath: path] == true) },
                      put: { $1[keyPath: path] = $0[keyPath: path] == true ? true : nil })
    }

    private static func toggle(_ id: String, _ title: String, _ path: WritableKeyPath<Machine, Bool>,
                               has: @escaping (Machine) -> Bool = { _ in true }) -> CopiedSetting {
        CopiedSetting(id: id, title: title, has: has, shown: { word($0[keyPath: path]) },
                      put: { $1[keyPath: path] = $0[keyPath: path] })
    }

    private static func immersion(_ id: String, _ title: String, shown: @escaping (ImmersiveChoices) -> String,
                                  put: @escaping (ImmersiveChoices, inout ImmersiveChoices) -> Void,
                                  fits: @escaping (ImmersiveChoices) -> Bool = { _ in true }) -> CopiedSetting {
        CopiedSetting(id: id, title: title, has: { $0.system != .macos },
                      shown: { shown($0.immersiveChoices()) },
                      put: { from, to in
                          var choices = to.immersiveChoices()
                          put(from.immersiveChoices(), &choices)
                          to.immersion = choices
                      },
                      fits: { from, _ in fits(from.immersiveChoices()) })
    }

    /// Whether `chords` are all ones that `notvm` takes: a wrong one would keep the machine from starting.
    static func areShortcuts(_ choices: ImmersiveChoices) -> Bool {
        let held = ["ctrl", "option", "shift", "cmd"]
        let texts = Shortcut.Purpose.allCases.map { choices.shortcut($0).text }
        return Set(texts).count == texts.count && texts.allSatisfy { text in
            var parts = text.split(separator: "+", omittingEmptySubsequences: false).map(String.init)
            let key = parts.popLast() ?? ""
            return Shortcut.keys.values.contains(key) && parts.allSatisfy(held.contains)
                && Set(parts).count == parts.count && parts.filter { $0 != "shift" }.count >= 2
        }
    }

    /// A layout under the name it has for `system`: Windows has its own French and Spanish ones.
    private static func layout(_ id: String, for system: Machine.System) -> String {
        let plain = id.replacingOccurrences(of: "-windows", with: "")
        return system == .windows && ["fr", "es"].contains(plain) ? plain + "-windows" : plain
    }

    private static let ours: (Machine) -> Bool = { $0.system != .macos }
    private static let linux: (Machine) -> Bool = { $0.system == .linux || $0.system == .custom }
    private static let adapter: (Machine) -> Bool = { linux($0) && !$0.hidden }

    static var all: [CopiedSetting] {
        let host = ProcessInfo.processInfo.processorCount
        return [
            CopiedSetting(id: "cpus", title: String(localized: "Processor cores"), shown: { "\($0.cpus)" },
                          put: { $1.cpus = $0.cpus }, fits: { from, _ in (1...host).contains(from.cpus) }),
            CopiedSetting(id: "memory", title: String(localized: "Memory"), shown: { "\($0.memoryGB) GB" },
                          put: { $1.memoryGB = $0.memoryGB },
                          fits: { from, _ in (1...max(2, Machine.mostMemoryGB)).contains(from.memoryGB) }),
            flag("returnMemory", String(localized: "Give unused memory back to the Mac"), \.returnMemory, has: adapter),
            flag("background", String(localized: "Run at low priority"), \.background, has: ours),
            CopiedSetting(id: "cores", title: String(localized: "Which of the Mac’s cores to use"), has: ours,
                          shown: { ($0.cores ?? .any).label },
                          put: { $1.cores = $0.cores == .any ? nil : $0.cores }),
            flag("batterySaver", String(localized: "Efficiency cores on battery"), \.batterySaver, has: ours),
            CopiedSetting(id: "screen", title: String(localized: "Resolution"),
                          shown: { ScreenSize(width: $0.width, height: $0.height).label },
                          put: { ($1.width, $1.height) = ($0.width, $0.height) },
                          fits: { from, _ in (640...6144).contains(from.width) && (480...3456).contains(from.height) }),
            toggle("sound", String(localized: "Sound"), \.sound),
            flag("microphone", String(localized: "Microphone"), \.microphone),
            flag("camera", String(localized: "Camera"), \.camera, has: \.hasUSB),
            flag("fullScreen", String(localized: "Start in full screen"), \.fullScreen),
            CopiedSetting(id: "setupScreen", title: String(localized: "Setup screen at start"), has: ours,
                          shown: { word($0.setupScreen != false) },
                          put: { $1.setupScreen = $0.setupScreen == false ? false : nil }),
            toggle("graphics", String(localized: "Virtual graphics card"), \.graphics, has: adapter),
            toggle("acceleration", String(localized: "3D acceleration"), \.acceleration, has: adapter),
            flag("vulkan", "Vulkan", \.vulkan, has: adapter),
            CopiedSetting(id: "monitors", title: String(localized: "Monitors"), has: adapter,
                          shown: { "\($0.monitors ?? 1)" }, put: { $1.monitors = $0.monitors == 1 ? nil : $0.monitors },
                          fits: { from, _ in (1...Machine.mostMonitors).contains(from.monitors ?? 1) }),
            flag("immersive", String(localized: "Start in immersive mode"), \.immersive, has: ours),
            immersion("immersiveDisplay", String(localized: "Immersive mode display"),
                      shown: { $0.display.flatMap { $0.isEmpty ? nil : $0 }
                          ?? String(localized: "The one the window is on") },
                      put: { $1.display = $0.display ?? "" }),
            immersion("fillNotch", String(localized: "Use the space beside the notch"),
                      shown: { word($0.fillNotch == true) }, put: { $1.fillNotch = $0.fillNotch == true }),
            immersion("shortcuts", String(localized: "Immersive mode shortcuts"),
                      shown: { choices in
                          Shortcut.Purpose.allCases.map { choices.shortcut($0).label }.joined(separator: " ")
                      },
                      put: { $1.shortcuts = $0.shortcuts }, fits: areShortcuts),
            CopiedSetting(id: "share", title: String(localized: "Shared folder"),
                          shown: { ($0.share as NSString?)?.abbreviatingWithTildeInPath ?? String(localized: "None") },
                          put: { $1.share = $0.share },
                          fits: { from, _ in
                              guard let share = from.share else { return true }
                              var folder: ObjCBool = false
                              return share.hasPrefix("/") && Control.isOneLine(share)
                                  && FileManager.default.fileExists(atPath: share, isDirectory: &folder) && folder.boolValue
                          }),
            flag("shareWritable", String(localized: "The machine may change the folder"), \.shareWritable),
            flag("helper", String(localized: "Share the clipboard and files"), \.helper, has: ours),
            flag("printing", String(localized: "Offer this Mac’s printers"), \.printing, has: ours),
            flag("printingOpens", String(localized: "Open printed documents in Preview"), \.printingOpens, has: ours),
            CopiedSetting(id: "layout", title: String(localized: "Keyboard layout"), has: ours,
                          shown: { machine in
                              let id = machine.keyboard?.layout ?? "us"
                              return Machine.Keyboard.layouts(for: machine.system)
                                  .first { $0.id == layout(id, for: machine.system) }?.name ?? id
                          },
                          put: { from, to in
                              let id = layout(from.keyboard?.layout ?? "us", for: to.system)
                              var keyboard = to.keyboard ?? .init()
                              keyboard.layout = id == "us" ? nil : id
                              to.keyboard = keyboard == .init() ? nil : keyboard
                          },
                          fits: { from, to in
                              let id = layout(from.keyboard?.layout ?? "us", for: to.system)
                              return Machine.Keyboard.layouts(for: to.system).contains { $0.id == id }
                          }),
            CopiedSetting(id: "byCharacter", title: String(localized: "Type what this Mac’s keys show"), has: ours,
                          shown: { word($0.keyboard?.byCharacter == true) },
                          put: { from, to in
                              var keyboard = to.keyboard ?? .init()
                              keyboard.byCharacter = from.keyboard?.byCharacter == true ? true : nil
                              to.keyboard = keyboard == .init() ? nil : keyboard
                          }),
            flag("touchpad", String(localized: "Trackpad as a touchpad"), \.touchpad,
                 has: { ours($0) && $0.canHaveTouchpad }),
            flag("captureMouse", String(localized: "Capture the mouse"), \.captureMouse, has: ours),
            CopiedSetting(id: "gamePad", title: String(localized: "Game controller"),
                          has: { ours($0) && $0.canHaveGamepad },
                          shown: {
                              switch $0.gamePad {
                              case .none: String(localized: "None")
                              case .ordinary: String(localized: "Ordinary")
                              case .xinput: String(localized: "Xbox 360, with rumble")
                              }
                          },
                          put: { $1.gamePad = $0.gamePad }),
            flag("fingerprint", String(localized: "Fingerprint reader (Touch ID)"), \.fingerprint,
                 has: { ours($0) && $0.canHaveFingerprintReader }),
            CopiedSetting(id: "notifyWhenQuiet", title: String(localized: "Tell me when it finishes working"),
                          shown: { $0.notifyWhenQuiet.map { String(localized: "After \($0) min") } ?? word(false) },
                          put: { $1.notifyWhenQuiet = $0.notifyWhenQuiet },
                          fits: { from, _ in from.notifyWhenQuiet.map((1...120).contains) ?? true }),
            CopiedSetting(id: "autoSuspend", title: String(localized: "Suspend by itself"), has: \.hasControls,
                          shown: {
                              switch $0.autoSuspend?.when {
                              case nil: String(localized: "Never")
                              case .idle: String(localized: "When idle for \($0.autoSuspend?.minutes ?? 0) min")
                              case .unseen: String(localized: "When out of sight for \($0.autoSuspend?.minutes ?? 0) min")
                              }
                          },
                          put: { $1.autoSuspend = $0.autoSuspend },
                          fits: { from, _ in
                              from.autoSuspend.map { Machine.AutoSuspend.minutesRange.contains($0.minutes) } ?? true
                          }),
            CopiedSetting(id: "macIdle", title: String(localized: "Suspend when this Mac is idle"), has: \.hasControls,
                          shown: { $0.macSuspend?.idleMinutes.map { String(localized: "After \($0) min") } ?? word(false) },
                          put: { from, to in
                              var rule = to.macSuspend ?? MacSuspend()
                              rule.idleMinutes = from.macSuspend?.idleMinutes
                              to.macSuspend = rule.isOn ? rule : nil
                          },
                          fits: { from, _ in from.macSuspend?.idleMinutes.map(MacSuspend.idleRange.contains) ?? true }),
            CopiedSetting(id: "macBattery", title: String(localized: "Suspend when the battery is low"),
                          has: \.hasControls,
                          shown: {
                              $0.macSuspend?.batteryBelow.map { String(localized: "At \($0)% or below") } ?? word(false)
                          },
                          put: { from, to in
                              var rule = to.macSuspend ?? MacSuspend()
                              rule.batteryBelow = from.macSuspend?.batteryBelow
                              to.macSuspend = rule.isOn ? rule : nil
                          },
                          fits: { from, _ in
                              from.macSuspend?.batteryBelow.map(MacSuspend.batteryRange.contains) ?? true
                          }),
        ]
    }
}

/// The settings of one machine as they lie on the clipboard, under a type of notvm's own, so that nothing else pastes
/// them anywhere.
struct CopiedSettings: Codable, Equatable {
    static let type = NSPasteboard.PasteboardType("dev.ethanda.notvm.machine-settings")

    /// The `id` of each setting that was taken: those the machine it came from has.
    var taken: [String]
    /// A machine holding those and nothing else of the one it came from, apart from the kind of system.
    var values: Machine

    init(of machine: Machine) {
        var values = Machine(name: "", system: machine.system, disk: "")
        let settings = CopiedSetting.all.filter { $0.has(machine) }
        for setting in settings { setting.put(machine, &values) }
        (taken, self.values) = (settings.map(\.id), values)
    }

    static func on(_ pasteboard: NSPasteboard) -> CopiedSettings? {
        pasteboard.data(forType: type).flatMap { try? JSONDecoder().decode(CopiedSettings.self, from: $0) }
    }
}

/// What pasting would do to a machine.
struct PastePlan {
    struct Line: Equatable {
        let title, old, new: String
        var text: String { "\(title): \(old) → \(new)" }
    }

    let before: Machine
    var after: Machine
    var lines: [Line] = []
    var changed: [String] = []
    /// The settings that differ and that this machine cannot have.
    var leftOut: [String] = []

    init(_ copied: CopiedSettings, onto machine: Machine) {
        (before, after) = (machine, machine)
        for setting in CopiedSetting.all where copied.taken.contains(setting.id) {
            let old = setting.shown(machine), new = setting.shown(copied.values)
            guard old != new else { continue }
            guard setting.has(machine), setting.fits(copied.values, machine) else {
                leftOut.append(setting.title)
                continue
            }
            setting.put(copied.values, &after)
            changed.append(setting.id)
            lines.append(Line(title: setting.title, old: old, new: setting.shown(after)))
        }
    }

    var leftOutText: String? {
        leftOut.isEmpty ? nil
            : String(localized: "Left out, as this machine cannot have them: \(leftOut.formatted(.list(type: .and))).")
    }

    /// `machine` with what was pasted taken back. What was changed since in other settings stays.
    func undone(_ machine: Machine) -> Machine {
        if machine == after { return before }
        var machine = machine
        for setting in CopiedSetting.all where changed.contains(setting.id) { setting.put(before, &machine) }
        if before.immersion == nil, machine.immersion == before.immersiveChoices() { machine.immersion = nil }
        return machine
    }
}

extension Library {
    func copySettings(of id: UUID, to pasteboard: NSPasteboard? = nil) {
        guard let machine = machines.first(where: { $0.id == id }),
              let data = try? JSONEncoder().encode(CopiedSettings(of: machine)) else { return }
        let pasteboard = pasteboard ?? ClipboardState.shared.pasteboard()
        pasteboard.clearContents()
        pasteboard.setData(data, forType: CopiedSettings.type)
        ClipboardState.shared.look()
        Notices.shared.post(String(localized: "Copied the settings of “\(machine.name)”"), symbol: "slider.horizontal.3")
    }

    /// Settings go only onto a machine that is stopped: a running or suspended one keeps the hardware it has.
    func canPasteSettings(onto machine: Machine) -> Bool {
        !running.contains(machine.id) && !busy.contains(machine.id) && !isSuspended(machine)
    }

    static func pasteAlert(_ plan: PastePlan) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = String(localized: "Paste settings onto “\(plan.before.name)”?")
        alert.informativeText = [plan.lines.map(\.text).joined(separator: "\n"), plan.leftOutText]
            .compactMap { $0 }.joined(separator: "\n\n")
        alert.addButton(withTitle: String(localized: "Paste"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        return alert
    }

    /// Show what would change on a machine, change it if the person says so, and offer to take it back.
    func pasteSettings(onto id: UUID, from pasteboard: NSPasteboard? = nil,
                       confirm: @MainActor (NSAlert) -> Bool = { alert in
                           NSApp?.activate()
                           return alert.runModal() == .alertFirstButtonReturn
                       }) {
        guard let machine = machines.first(where: { $0.id == id }), canPasteSettings(onto: machine) else { return }
        guard let copied = CopiedSettings.on(pasteboard ?? ClipboardState.shared.pasteboard()) else {
            Notices.shared.post(String(localized: "There are no settings on the clipboard"), symbol: "clipboard")
            return
        }
        let plan = PastePlan(copied, onto: machine)
        guard !plan.lines.isEmpty else {
            Notices.shared.post(plan.leftOutText ?? String(localized: "“\(machine.name)” already has these settings"),
                                symbol: "slider.horizontal.3", lasting: Notices.withAction)
            return
        }
        // It may have been started, or changed, while the question stood.
        guard confirm(Self.pasteAlert(plan)), let now = machines.first(where: { $0.id == id }),
              canPasteSettings(onto: now) else { return }
        var pasted = PastePlan(copied, onto: now)
        update(pasted.after)
        pasted.after = machines.first { $0.id == id } ?? pasted.after
        Notices.shared.post(String(localized: "Pasted settings onto “\(now.name)”"), symbol: "slider.horizontal.3",
                            action: .init(title: String(localized: "Undo")) { [weak self] in
            guard let self, let current = machines.first(where: { $0.id == id }) else { return }
            guard canPasteSettings(onto: current) else {
                alert(String(localized: "“\(current.name)” could not do that"),
                      String(localized: "Shut the machine down first."))
                return
            }
            update(pasted.undone(current))
        })
    }
}

/// The two entries, for the Edit menu and a machine's own menu in the sidebar.
struct SettingsCopyButtons: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        Button("Copy Settings", systemImage: "slider.horizontal.3") {
            if let machine { library.copySettings(of: machine.id) }
        }
        .help("Copy this machine’s settings, to paste onto another")
        .disabled(machine == nil)
        Button("Paste Settings…", systemImage: "square.and.arrow.down.on.square") {
            if let machine { library.pasteSettings(onto: machine.id) }
        }
        .help("Give this machine the copied settings, after showing what changes")
        .disabled(!(machine.map(library.canPasteSettings) ?? false) || !ClipboardState.shared.hasSettings)
    }
}

extension PaletteCommand {
    /// The same in the command palette.
    @MainActor static func copyingSettings(_ machine: Machine, in library: Library) -> [PaletteCommand] {
        var commands = [PaletteCommand(id: "copy-settings \(machine.id)",
                                       title: String(localized: "Copy Settings of \(machine.name)"),
                                       symbol: "slider.horizontal.3", tags: machine.tags ?? [], queryOnly: true) {
            library.copySettings(of: machine.id)
        }]
        if ClipboardState.shared.hasSettings, library.canPasteSettings(onto: machine) {
            commands.append(PaletteCommand(id: "paste-settings \(machine.id)",
                                           title: String(localized: "Paste Settings onto \(machine.name)…"),
                                           symbol: "square.and.arrow.down.on.square", tags: machine.tags ?? [],
                                           queryOnly: true) { library.pasteSettings(onto: machine.id) })
        }
        return commands
    }
}
