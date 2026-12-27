import SwiftUI

/// Safe Start: a stopped machine is started once with the plainest settings that still show a desktop. The saved machine
/// is not changed. What it was started with is in its launch record, which is how a run is known to be a safe one, also
/// after notvm has been quit and opened again, and how a safe run that was suspended resumes as it was.
extension Machine {
    /// This machine as a safe start runs it. What it is made of and what its system needs to boot stays: firmware, disks,
    /// TPM, Secure Boot, network card, hardware and serial numbers, installer and shared folder.
    var safelyStarted: Machine {
        var plain = self
        (plain.width, plain.height) = (1280, 800)
        (plain.monitors, plain.acceleration, plain.vulkan) = (nil, false, nil)
        (plain.microphone, plain.camera, plain.fingerprint) = (nil, nil, nil)
        (plain.gamepad, plain.xinputGamepad, plain.touchpad, plain.captureMouse) = (nil, nil, nil, nil)
        (plain.fullScreen, plain.immersive) = (nil, nil)
        if let developer {
            var kept = Developer()
            // The network card's address and the machine's own names are who it is; the ports and the sandbox are this
            // Mac's side of it.
            (kept.mac, kept.profile, kept.forward, kept.sandbox) =
                (developer.mac, developer.profile, developer.forward, developer.sandbox)
            kept.options = Self.keptBySafeStart(developer.options)
            plain.developer = kept
        }
        plain.safeStart = true
        return plain
    }

    /// Of the options typed for a machine, those that say what it is, keep it from a network, or keep its disk as it
    /// was. Without them its system would find another machine, or the machine reach what it is kept from.
    static func keptBySafeStart(_ options: String) -> String {
        let alone: Set<Substring> = [
            "--no-tpm", "--secure-boot", "--stealth", "--no-usb", "--no-usb-display", "--no-audio", "--local-clock",
            "--no-net", "--host-only", "--sandbox", "--no-sandbox", "--disposable",
        ]
        let withValue: Set<Substring> = [
            "--nvram", "--mac", "--profile", "--midr", "--nic", "--vm-network", "--second-disk", "--password-keychain",
        ]
        var kept: [Substring] = []
        var words = options.split(separator: " ")[...]
        while let word = words.popFirst() {
            if alone.contains(word) {
                kept.append(word)
            } else if withValue.contains(word), let value = words.popFirst() {
                kept += [word, value]
            }
        }
        return kept.joined(separator: " ")
    }
}

extension Library {
    /// Whether the machine can be started this way. Not one that is suspended: its saved state fits only what it was
    /// suspended with, and would be lost.
    func canSafeStart(_ machine: Machine) -> Bool {
        !running.contains(machine.id) && !busy.contains(machine.id) && machine.template != true && !isSuspended(machine)
    }

    /// Not `canSafeStart`: one that has just stopped still counts as running for a moment, and `start` refuses one that
    /// does run.
    func safeStart(_ machine: Machine) {
        guard !FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk)) else { return }
        _ = start(machine, safe: true)
    }

    /// Whether the machine runs, or is suspended, in a safe start.
    func isSafeRun(_ machine: Machine) -> Bool {
        (running.contains(machine.id) || isSuspended(machine)) && runRecord(of: machine.id)?.safeStart == true
    }

    /// What `start` is to run: `machine` itself, or its safe form where that is asked for. One resuming a run that was
    /// a safe one gets the hardware of that run, as its saved state fits nothing else: the settings may have been
    /// changed since, which waits for the next ordinary start.
    func toStart(_ machine: Machine, safe: Bool) -> Machine {
        if safe { return machine.safelyStarted }
        guard FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk)),
              var started = launchRecord(of: machine.id), started.safeStart == true else { return machine }
        started.safeStart = nil
        var resumed = Self.keepingLaunchedHardware(started, now: machine)
        (resumed.fullScreen, resumed.immersive, resumed.safeStart) = (nil, nil, true)
        return resumed
    }
}

/// The menus' item. It is off where a safe start is not offered.
struct SafeStartButton: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        Button("Safe Start", systemImage: "shield") { if let machine { library.safeStart(machine) } }
            .help(Self.what)
            .disabled(!(machine.map(library.canSafeStart) ?? false))
    }

    static var what: String {
        String(localized: "Start once at 1280 × 800, with one monitor and no 3D, camera, microphone or USB devices")
    }
}

/// The More menu of a machine that is off, at the far end of the toolbar where a running one has its own.
struct StoppedMachineTools: ToolbarContent {
    let library: Library
    let machine: Machine

    var body: some ToolbarContent {
        ToolbarSpacer(.flexible)
        ToolbarItem {
            Menu("More", systemImage: "ellipsis") { SafeStartButton(library: library, machine: machine) }
                .menuIndicator(.hidden)
                .disabled(library.showingPalette || library.previewing != nil)
                .help("More for this machine")
                .accessibilityHidden(true, isEnabled: library.showingPalette || library.previewing != nil)
        }
    }
}

/// On a machine's page, for as long as a safe start lasts.
struct SafeStartNote: View {
    @Environment(Library.self) private var library
    let machine: Machine

    var body: some View {
        if library.isSafeRun(machine) {
            PageBanner(symbol: "shield", color: .secondary) {
                Text(library.running.contains(machine.id)
                     ? "This is a safe start: 1280 × 800, one monitor, no 3D, camera, microphone or USB devices. Your settings are unchanged, and the next start is an ordinary one."
                     : "Suspended in a safe start. Resume goes on with the same plain settings.")
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
            } actions: {}
            .padding(.horizontal, Space.page)
            .padding(.bottom, Space.small)
        }
    }
}

extension PaletteCommand {
    @MainActor static func safeStart(of machine: Machine, in library: Library) -> [PaletteCommand] {
        guard library.canSafeStart(machine) else { return [] }
        return [PaletteCommand(id: "safe-start \(machine.id)", title: String(localized: "Safe Start \(machine.name)"),
                               symbol: "shield", tags: machine.tags ?? [], queryOnly: true) {
            library.safeStart(machine)
        }]
    }
}
