import SwiftUI

// The words and controls of each of the welcome's steps. Each page fills the whole welcome, 720 by 540 points, and
// leaves room for the laptop, which is drawn under it and stays when the page changes.

/// The first step: the website's opening, at the size of a sheet.
struct HelloPage: View {
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(spacing: 12) {
            RisingHeadline(lines: [String(localized: "It thinks it’s"), String(localized: "a laptop.")], size: 48,
                           tracking: -2, delay: 0.1)
                .foregroundStyle(Ink.primary(scheme))
                .welcomeHeadline(.hello)
            Text("Linux and Windows on your Mac, in a machine that tries not to look like one.")
                .font(.system(size: 16))
                .foregroundStyle(Ink.muted(scheme))
                .multilineTextAlignment(.center)
                .frame(maxWidth: 420)
                .unblurs(delay: 0.45)
        }
        .padding(.top, 50)
        .frame(width: 720, height: 540, alignment: .top)
    }
}

/// The second step: what the first machine runs, and where its installer comes from.
struct SystemPage: View {
    @Binding var system: Machine.System
    @Binding var pick: Pick
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let choices = Pick.choices(for: system)
        let needs = OnboardingView.needs(system: system, pick: pick)
        ZStack(alignment: .top) {
            VStack(spacing: 6) {
                RisingHeadline(lines: [String(localized: "What should it run first?")], size: 30, tracking: -0.9)
                    .foregroundStyle(Ink.primary(scheme))
                    .welcomeHeadline(.system)
                Text("Pick a system, and where its installer comes from. You can make more machines later.")
                    .font(.system(size: 14))
                    .foregroundStyle(Ink.muted(scheme))
                    .unblurs(delay: 0.1)
            }
            .padding(.top, 50)
            VStack(spacing: 10) {
                GlassSegmentedPicker(label: String(localized: "System"), values: OnboardingView.systems, selection: $system,
                                     title: OnboardingView.systemTitle, focusOnAppear: true)
                    .frame(width: 380)
                    .arrives(1)
                // Every system has this row, Windows and Custom with their one choice, so that the step keeps one
                // shape and nothing below the picker moves as the system changes.
                ZStack {
                    HStack(spacing: 10) {
                        Text("Install").font(.system(size: 12)).foregroundStyle(Ink.muted(scheme))
                        ChipRow(values: choices, selection: $pick, title: \.title)
                            .fixedSize()
                    }
                    .id(system)
                    .transition(reduceMotion ? .opacity : .rise)
                }
                .frame(height: 34)
                .arrives(2)
                ZStack {
                    Text(needs)
                        .font(.system(size: 13))
                        .foregroundStyle(Ink.muted(scheme))
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(width: 480)
                        .id(needs)
                        .transition(.modifier(active: Unfocused(blur: 4, opacity: 0), identity: Unfocused(blur: 0, opacity: 1)))
                }
                .frame(minHeight: 36, alignment: .top)
                .arrives(3)
            }
            .padding(.top, 350)
        }
        .frame(width: 720, height: 540, alignment: .top)
    }
}

/// Fades through a blur, for words that change in place.
private struct Unfocused: ViewModifier {
    var blur: CGFloat
    var opacity: Double

    func body(content: Content) -> some View { content.blur(radius: blur).opacity(opacity) }
}

/// The third step: which laptop new machines pass for, and what is really underneath.
struct DisguisePage: View {
    @Binding var model: String
    let system: Machine.System
    let serial: String
    @Binding var revealed: Bool
    @Binding var swept: Bool
    var restingRow: Int?
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ShuffleText(text: OnboardingView.headline(chip: model))
                .font(.system(size: 30, weight: .bold))
                .tracking(-0.9)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .foregroundStyle(Ink.primary(scheme))
                .accessibilityAddTraits(.isHeader)
                .welcomeHeadline(.disguise)
                .arrives(0)
            Text(system == .macos
                 ? "This is for the Linux and Windows machines you make. A macOS machine stays a Mac."
                 : "Pick the laptop it passes for. Move over the card to see what is really there.")
                .font(.system(size: 13))
                .foregroundStyle(Ink.muted(scheme))
                .fixedSize(horizontal: false, vertical: true)
                .arrives(1)
            ChipRow(values: OnboardingView.chips, selection: $model, title: OnboardingView.chipTitle, alignment: .leading,
                    focusOnAppear: true)
                .arrives(1)
            NameplateCard(plate: Nameplate.forChip(model), serial: serial, revealed: $revealed, swept: $swept,
                          restingRow: restingRow)
                .arrives(2)
            Button {
                withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : nil) { revealed.toggle() }
            } label: {
                Text(revealed ? "Put the Disguise Back On" : "Show What’s Underneath")
                    .font(.system(size: 13, weight: .medium))
                    .contentTransition(.opacity)
            }
            .welcomeButton(.link)
            .arrives(3)
            Text("Only the names it reports change, not the hardware. New Linux and Windows machines start with these; change them on a machine’s Hardware tab.")
                .font(.callout)
                .foregroundStyle(Ink.muted(scheme))
                .fixedSize(horizontal: false, vertical: true)
                .arrives(3)
        }
        .frame(width: 396, alignment: .leading)
        .padding(.top, 54)
        .padding(.leading, 300)
        .frame(width: 720, height: 540, alignment: .topLeading)
    }
}

/// The fourth step: suspend the laptop and resume it, with everything where it was.
struct SuspendPage: View {
    let asleep: Bool
    let nap: OnboardingView.Nap
    let memory: Int
    let toggle: () -> Void
    @FocusState private var focused: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static func status(_ nap: OnboardingView.Nap) -> String {
        switch nap {
        case .first: String(localized: "Running.")
        case .suspended: String(localized: "Suspended. It isn’t using your Mac’s memory.")
        case .resumed: String(localized: "Running again, right where you left off.")
        }
    }

    var body: some View {
        ZStack(alignment: .top) {
            VStack(spacing: 6) {
                RisingHeadline(lines: [String(localized: "Pick up where you left off.")], size: 30, tracking: -0.9)
                    .foregroundStyle(Ink.primary(scheme))
                    .welcomeHeadline(.suspend)
                Text("Suspend a machine and everything open in it is kept. Resume it and it’s all still there. Try it.")
                    .font(.system(size: 13))
                    .foregroundStyle(Ink.muted(scheme))
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 440)
                    .unblurs(delay: 0.1)
            }
            .padding(.top, 50)
            VStack(spacing: 10) {
                HStack(spacing: 12) {
                    MemoryCapsule(gigabytes: asleep ? 0 : memory)
                    Button(action: toggle) {
                        Label(asleep ? "Resume" : "Suspend", systemImage: asleep ? "play.fill" : "moon.zzz.fill")
                            .contentTransition(.symbolEffect(.replace))
                    }
                    .welcomeButton(.glass)
                    .controlSize(.large)
                    .focused($focused)
                }
                .arrives(1)
                ZStack {
                    Text(Self.status(nap))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(Ink.primary(scheme))
                        .id(nap)
                        .transition(reduceMotion ? .opacity : .asymmetric(
                            insertion: .modifier(active: StatusRise(y: 10, blur: 6, opacity: 0),
                                                 identity: StatusRise(y: 0, blur: 0, opacity: 1)),
                            removal: .opacity))
                }
                .animation(reduceMotion ? .easeInOut(duration: 0.2) : .easeOut(duration: 0.5), value: nap)
                .frame(height: 18)
                .arrives(2)
                Text("A suspended machine comes back in moments, not a boot.")
                    .font(.callout)
                    .foregroundStyle(Ink.muted(scheme))
                    .arrives(3)
            }
            .padding(.top, 392)
        }
        .frame(width: 720, height: 540, alignment: .top)
        .task {
            // Space presses the button at once; Return still means Continue.
            try? await Task.sleep(for: .milliseconds(50))
            focused = true
        }
    }
}

private struct StatusRise: ViewModifier {
    var y: CGFloat
    var blur: CGFloat
    var opacity: Double

    func body(content: Content) -> some View { content.offset(y: y).blur(radius: blur).opacity(opacity) }
}

/// The fifth step: three settings, each acted out on the stage when it is changed.
struct HabitsPage: View {
    @Binding var menuBar: Bool
    @Binding var keepAwake: Bool
    @Binding var notify: Bool
    let peeking: Bool
    let banner: Bool
    let machine: String
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        // The headline first, at the top as on every other step; then the stage, a menu bar over a smaller laptop,
        // where the menu and the notification play; then the switches, clear of the buttons below.
        ZStack(alignment: .top) {
            VStack(spacing: 4) {
                RisingHeadline(lines: [String(localized: "Make it feel at home.")], size: 30, tracking: -0.9, delay: 0.05)
                    .foregroundStyle(Ink.primary(scheme))
                    .welcomeHeadline(.habits)
                Text("Each can be changed any time in Settings.")
                    .font(.system(size: 13))
                    .foregroundStyle(Ink.muted(scheme))
                    .unblurs(delay: 0.15)
            }
            .padding(.top, 50)
            MockMenuBar(showsItem: menuBar, peeking: peeking, machine: machine)
                .padding(.top, Self.menuBarTop)
                .dropsIn()
            GlassEffectContainer {
                VStack(spacing: 0) {
                    HabitRow(symbol: "menubar.rectangle", title: String(localized: "Show machines in the menu bar"),
                             detail: String(localized: "See what’s running, and open it, from anywhere."), isOn: $menuBar)
                        .arrives(1)
                    divider
                    HabitRow(symbol: keepAwake ? "sun.max.fill" : "moon.zzz.fill",
                             title: String(localized: "Keep the Mac awake while a machine runs"),
                             detail: String(localized: "So a long install isn’t cut short."), isOn: $keepAwake, tint: .orange)
                        .arrives(2)
                    divider
                    HabitRow(symbol: notify ? "bell.badge.fill" : "bell.slash.fill",
                             title: String(localized: "Tell me when a machine stops or a download ends"),
                             detail: String(localized: "A notification while you’re using another app."),
                             isOn: $notify, tint: .red)
                        .arrives(3)
                }
                .padding(.vertical, 2)
                .welcomeGlass(.rect(cornerRadius: 16))
            }
            .frame(width: 480)
            .padding(.top, 318)
            if banner {
                // At the top right of the drawn screen, just under its menu bar, where a real one comes in.
                MockNotification(machine: machine)
                    .frame(width: MockMenuBar.width - 2 * MockMenuBar.inset, alignment: .trailing)
                    .padding(.top, Self.menuBarTop + MockMenuBar.height + MockMenuBar.inset)
                    .transition(reduceMotion ? .opacity : .offset(x: 260).combined(with: .opacity))
                    .accessibilityHidden(true)
            }
        }
        .frame(width: 720, height: 540, alignment: .top)
    }

    private var divider: some View {
        Rectangle().fill(Ink.muted(scheme).opacity(0.2)).frame(height: 0.5).padding(.leading, 52)
    }

    /// Where the drawn menu bar's top is.
    private static let menuBarTop = 116.0
}

/// The last step: one button that names what it makes.
struct ReadyPage: View {
    let summary: String
    /// For a system installed from an image of the user's own: the file chosen so far, which the button waits for.
    var needsFile = false
    var file: URL?
    var windows = false
    var choose: () -> Void = {}
    /// Goes to an image that fits, from the warning under one built for Intel.
    var getARM64: () -> Void = {}
    /// For a system notvm downloads: what is being fetched and how far asking about it has got.
    var installer: Installer?
    var readiness = OnboardingView.Readiness.form
    var changeDetails: () -> Void = {}
    /// The line under a system notvm downloads, while there is no offer to show.
    static func laterWords(_ readiness: OnboardingView.Readiness) -> String {
        switch readiness {
        case .coming: String(localized: "This installer is already downloading. All Machines shows how far it has got.")
        case .looking: String(localized: "Or drop an installer of your own on the window.")
        case .form, .offered: String(localized: "Make it now, or drop an installer on the window whenever you like.")
        }
    }

    /// What is said of the chosen file. Another program's disk is copied rather than installed from.
    static func fileWords(_ file: URL?) -> String {
        guard let file else { return String(localized: "Installs from an image file of your own.") }
        // Cloud images are often qcow2 under the name of a raw disk, so what the file holds counts too.
        if Library.isForeign(file) {
            return String(localized: "Starts with a copy of the disk in “\(file.lastPathComponent)”.")
        }
        return String(localized: "Installing from “\(file.lastPathComponent)”.")
    }

    private var offered: Bool { if case .offered = readiness { !needsFile } else { false } }
    private var intel: Bool { needsFile && file.map { IntelImage.looks(like: $0.lastPathComponent) } == true }
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(spacing: 6) {
            RisingHeadline(lines: [String(localized: "Ready when"), String(localized: "you are.")], size: 48,
                           tracking: -2)
                .foregroundStyle(Ink.primary(scheme))
                .welcomeHeadline(.ready)
            Text(summary)
                .font(.system(size: 17, weight: .semibold))
                .foregroundStyle(Ink.primary(scheme))
                .unblurs(delay: 0.25)
            if needsFile {
                VStack(spacing: 6) {
                    Text(Self.fileWords(file))
                        .font(.system(size: 14))
                        .lineLimit(1).truncationMode(.middle)
                        .foregroundStyle(Ink.muted(scheme))
                        .multilineTextAlignment(.center)
                    if intel {
                        Label(IntelImage.warning, systemImage: "exclamationmark.triangle")
                            .font(.system(size: 13))
                            .foregroundStyle(.orange)
                    }
                    HStack(spacing: 14) {
                        Button(file == nil ? "Choose a File…" : "Choose Another…", action: choose)
                            .welcomeButton(.link)
                        if intel {
                            Button("Get an ARM64 Installer", action: getARM64).welcomeButton(.link)
                        } else if windows {
                            WindowsGuideButton(title: "How to Get Windows 11…")
                                .welcomeButton(.link)
                        }
                    }
                }
                .frame(maxWidth: 480)
                .unblurs(delay: 0.33)
            } else if let installer, case .offered(let offer, _) = readiness {
                VStack(spacing: 6) {
                    OfferText(offer: offer, fallback: installer.size, font: .system(size: 14))
                        .lineLimit(1).truncationMode(.middle)
                    RoomNote(installer: installer, offer: offer)
                    Button("Change Details…", action: changeDetails)
                        .welcomeButton(.link)
                        .accessibilityHint("Opens New Machine, to choose the name, the disk size and more")
                }
                .frame(maxWidth: 480)
                .unblurs(delay: 0.33)
            } else {
                Text(Self.laterWords(readiness))
                    .font(.system(size: 14))
                    .foregroundStyle(Ink.muted(scheme))
                    .unblurs(delay: 0.33)
            }
            // The warning, and what is said of a download, take this line's room above the laptop.
            if !intel && !offered {
                Text("Help ▸ Welcome to notvm brings this back.")
                    .font(.callout)
                    .foregroundStyle(Ink.muted(scheme))
                    .unblurs(delay: 0.41)
            }
        }
        .padding(.top, 40)
        .frame(width: 720, height: 540, alignment: .top)
    }
}

extension View {
    /// The headline of a step: what VoiceOver goes to when the step arrives, with where the step is in the welcome.
    func welcomeHeadline(_ step: OnboardingView.Step) -> some View { modifier(WelcomeHeadline(step: step)) }

    /// Drops in from just above, a moment after it appears.
    func dropsIn() -> some View { modifier(DropIn()) }
}

private struct WelcomeHeadline: ViewModifier {
    let step: OnboardingView.Step
    @AccessibilityFocusState private var focused: Bool
    @Environment(\.stillFrame) private var stillFrame

    func body(content: Content) -> some View {
        let located = content
            .accessibilityValue(Text("Step \(step.rawValue + 1) of \(OnboardingView.Step.allCases.count)"))
        // A picture has no VoiceOver to move, and the image renderer cannot draw what would move it.
        if stillFrame {
            located
        } else {
            located
                .accessibilityFocused($focused)
                .task {
                    try? await Task.sleep(for: .milliseconds(300))
                    focused = true
                }
        }
    }
}

private struct DropIn: ViewModifier {
    @State private var here = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame

    func body(content: Content) -> some View {
        let shown = here || stillFrame
        content
            .offset(y: shown || reduceMotion ? 0 : -12)
            .opacity(shown ? 1 : 0)
            .onAppear {
                withAnimation(reduceMotion ? .easeOut(duration: 0.2) : Animation.flow.delay(0.1)) { here = true }
            }
    }
}
