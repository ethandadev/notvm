import SwiftUI

extension Settings {
    static let onboarded = "onboarded"
    static let notify = "notifyWhenStopped"
}

/// What the app asks and shows the first time it opens (and from Help, any time).
struct OnboardingView: View {
    @Environment(Library.self) private var library
    @Environment(\.dismiss) private var dismiss
    @AppStorage(Settings.onboarded) private var onboarded = false
    @AppStorage(Settings.menuBar) private var menuBar = true
    @AppStorage(Settings.keepAwake) private var keepAwake = false
    @AppStorage(Settings.notify) private var notify = true
    /// Asks for the New Machine form once this sheet has gone.
    var onMake: () -> Void = {}

    private enum Step: Int, CaseIterable { case welcome, tour, system, settings, ready }
    @State private var step = Step.welcome
    @State private var system = Machine.System.linux
    @State private var waved = false

    var body: some View {
        VStack(spacing: 0) {
            VStack(spacing: 14) { content }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(.horizontal, 40)
                .padding(.top, 30)
                .id(step)
                .transition(.push(from: .trailing))
            HStack {
                Button("Back") { move(-1) }.opacity(step == .welcome ? 0 : 1).disabled(step == .welcome)
                Spacer()
                HStack(spacing: 6) {
                    ForEach(Step.allCases, id: \.self) {
                        Capsule()
                            .fill($0 == step ? Color.accentColor : .secondary.opacity(0.3))
                            .frame(width: $0 == step ? 20 : 7, height: 7)
                    }
                }
                .accessibilityHidden(true)
                Spacer()
                if step == .ready {
                    Button("Make a Machine") { finish(creating: true) }.buttonStyle(.borderedProminent)
                } else {
                    Button("Continue") { move(1) }.buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction)
                }
            }
            .padding(20)
        }
        .frame(width: 560, height: 470)
        .interactiveDismissDisabled(false)
        .onDisappear { onboarded = true }
    }

    private func move(_ by: Int) {
        withAnimation(.flow) { step = Step(rawValue: min(max(step.rawValue + by, 0), Step.ready.rawValue)) ?? step }
    }

    private func finish(creating: Bool) {
        onboarded = true
        library.preferredSystem = system
        if creating { onMake() }
        dismiss()
    }

    @ViewBuilder
    private var content: some View {
        switch step {
        case .welcome:
            Image(systemName: "notequal.square.fill")
                .font(.system(size: 68))
                .foregroundStyle(.tint)
                .symbolEffect(.bounce, value: waved)
                .onAppear { waved = true }
                .tilts(by: 24, lift: 1.08, corner: 16, casts: false)
            Text("Welcome to notvm").font(.largeTitle.bold())
            Text("Run Windows and Linux on your Apple silicon Mac, as machines that look as little like virtual ones as they can.")
                .multilineTextAlignment(.center)
                .foregroundStyle(.secondary)
        case .tour:
            Text("What you can do").font(.title.bold())
            VStack(alignment: .leading, spacing: 14) {
                row("macwindow", "A pointer that just moves", "No capturing the mouse: it follows the Mac's, in and out of the window.").arrives(1)
                row("pause.circle", "Pause and pick up", "Freeze a machine, with its clock, and resume it where it was.").arrives(2)
                row("camera.on.rectangle", "Snapshots and clones", "Go back to how a machine was, or copy it in a moment.").arrives(3)
                row("square.grid.2x2", "See them all", "Live pictures of every running machine, in the app and the menu bar.").arrives(4)
                row("externaldrive.connected.to.line.below", "Hardware of the Mac", "USB devices, Wi-Fi, Bluetooth, shared folders and sound.").arrives(5)
            }
        case .system:
            Text("What will you run?").font(.title.bold())
            Picker("System", selection: $system) {
                ForEach(Machine.System.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            Text(needs)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                .foregroundStyle(.secondary)
        case .settings:
            Text("A few choices").font(.title.bold())
            Form {
                Toggle("Show machines in the menu bar", isOn: $menuBar)
                Toggle("Keep the Mac awake while a machine runs", isOn: $keepAwake)
                Toggle("Tell me when a machine stops", isOn: $notify)
            }
            .formStyle(.grouped)
            Text("You can change these later in Settings.").font(.caption).foregroundStyle(.secondary)
        case .ready:
            Image(systemName: "checkmark.circle.fill")
                .font(.system(size: 60))
                .foregroundStyle(.green)
                .symbolEffect(.bounce, value: step)
            Text("You are ready").font(.largeTitle.bold())
            Text("Make your first machine now, or drop a disk image or an installer on the window whenever you like. Help ▸ Welcome brings this back.")
                .multilineTextAlignment(.center)
                .foregroundStyle(.secondary)
            Button("Not now") { finish(creating: false) }.buttonStyle(.link)
        }
    }

    private var needs: String {
        switch system {
        case .windows:
            "You need an ARM64 Windows 11 disk image (.iso) and a licence of your own. notvm gives it a TPM and Secure Boot, so Windows 11 installs. Give it 4 cores and 8 GB of memory or more."
        case .macos:
            "Fetch macOS from the Installers page, or drop a restore image (.ipsw) on the window. It needs 64 GB of disk and installs the first time the machine starts."
        case .linux:
            "Any ARM64 distribution with an installer image (.iso) works: Debian, Ubuntu, Fedora, Arch. Give it 2 cores and 4 GB of memory to begin with."
        default:
            "Pick the hardware yourself, under Custom: the network card, Secure Boot, TPM and USB. This is for other systems, and is not tested."
        }
    }

    private func row(_ symbol: String, _ title: LocalizedStringKey, _ text: LocalizedStringKey) -> some View {
        HStack(alignment: .top, spacing: 14) {
            Image(systemName: symbol).font(.title2).foregroundStyle(.tint).frame(width: 34)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.headline)
                Text(text).font(.callout).foregroundStyle(.secondary)
            }
        }
    }
}
