import SwiftUI

/// The one thing the palette can be asked that is no action or machine: whether this is a virtual machine.
enum PaletteQuestion {
    /// Whether `text` is that question, whatever its case, accents and punctuation. The whole of it has to be: a word
    /// of the question alone, or the question with more around it, is a search like any other.
    static func asks(_ text: String) -> Bool {
        let words = text.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: .current)
            // "V.M." is one word, and so is "you're".
            .replacing(#/[.'’]/#, with: "")
            .split { !$0.isLetter && !$0.isNumber }
            .joined(separator: " ")
        return words.wholeMatch(of:
            #/((are|r) (you|u)|is (this|it)|am i( in)?) ((really|actually|just) )?(((a|an) )?(vm|virtual machine|virtual)|(a )?real( (computer|laptop|machine|pc))?)( or not)?/#
        ) != nil
    }

    /// What is said when there is no machine to speak of.
    static var nobody: String {
        String(localized: "Nobody’s here yet. When they are, please don’t tell them.")
    }

    /// All of the answer in one go, as VoiceOver hears it.
    static func spoken(about machine: Machine?) -> String {
        let quiet = String(localized: "Shh. It can hear you.")
        guard let machine else { return Announcements.joined([quiet, nobody]) }
        return Announcements.joined([quiet, belief(of: machine), String(localized: "So are you.")])
    }

    /// The machine the answer names: the one whose page is open, else one that is running, else the first.
    static func machine(of machines: [Machine], open: Machine?, running: Set<UUID>) -> Machine? {
        open ?? machines.first { running.contains($0.id) } ?? machines.first
    }

    /// What `machine` takes itself for, said so that it is true of it.
    static func belief(of machine: Machine) -> String {
        // A name without end would push the end of the sentence out of sight.
        let whole = machine.name.trimmingCharacters(in: .whitespacesAndNewlines)
        let name = whole.count <= 48 ? whole
            : whole.prefix(24).trimmingCharacters(in: .whitespaces) + "…"
                + whole.suffix(16).trimmingCharacters(in: .whitespaces)
        // macOS runs on Apple's framework, which passes it off as no other maker's laptop.
        if machine.system == .macos {
            return String(localized: "“\(name)” thinks it’s a Mac, and on a Mac it’s doing a great job.")
        }
        // A file of the person's own names the hardware, and it is not read for this.
        if machine.advanced.profile != nil {
            return String(localized: "“\(name)” thinks it’s a real laptop, and it’s doing a great job.")
        }
        // As the guest is told: the name typed for it, its model's, or notvm's own.
        let laptop = Identity.clean(machine.identity?.product) ?? Model.named(machine.identity?.model)?.id
            ?? "ThinkPad X1 Carbon"
        // "An ASUS" and "an HP", by how they are said.
        if laptop.hasPrefix("HP ") || "AEIO".contains(laptop.prefix(1)) {
            return String(localized: "“\(name)” thinks it’s an \(laptop), and it’s doing a great job.")
        }
        return String(localized: "“\(name)” thinks it’s a \(laptop), and it’s doing a great job.")
    }
}

/// What the palette shows in place of "nothing matches" when it is asked that: the app's laptop, small, which nods as
/// it arrives and then rests, and a quiet word about the machine.
struct PaletteScene: View {
    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame
    /// Whether it has arrived: it starts no taller than the words it takes the place of, and grows into its own room.
    @State private var arrived = false

    private var still: Bool { reduceMotion || stillFrame }

    var body: some View {
        let machine = PaletteQuestion.machine(of: library.machines, open: library.selected, running: library.running)
        VStack(spacing: 6) {
            laptop(machine?.system ?? .linux)
                .padding(.bottom, 8)
            Text("Shh. It can hear you.").font(.title3.weight(.medium))
            if let machine {
                Text(PaletteQuestion.belief(of: machine))
                Text("So are you.").font(.callout).foregroundStyle(.secondary).padding(.top, 4)
            } else {
                Text(PaletteQuestion.nobody)
            }
        }
        .multilineTextAlignment(.center)
        // Every line of it, however long a name makes them.
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 40)
        .padding(.vertical, 20)
        .frame(maxWidth: .infinity)
        .opacity(arrived || still ? 1 : 0)
        .frame(height: arrived || still ? nil : 70, alignment: .top)
        .clipped()
        .onAppear {
            withAnimation(still ? nil : .easeOut(duration: 0.3)) { arrived = true }
            // Once, as it arrives: the field keeps the keyboard, so nothing else would say it.
            AccessibilityNotification.Announcement(PaletteQuestion.spoken(about: machine)).post()
        }
    }

    /// Asleep with its light on, and its lid dipping once. Nothing of it moves after that.
    private func laptop(_ system: Machine.System) -> some View {
        KeyframeAnimator(initialValue: 108.0, trigger: arrived && !still) { opening in
            Laptop(pose: LaptopPose(opening: opening, width: 104, x: 90, y: 35),
                   screen: GuestScreen(system: system, mode: .desktop), lean: 0, sleeping: true, label: "",
                   stage: CGSize(width: 180, height: 94))
        } keyframes: { _ in
            LinearKeyframe(108, duration: 0.45)
            CubicKeyframe(86, duration: 0.22)
            CubicKeyframe(111, duration: 0.28)
            CubicKeyframe(108, duration: 0.2)
        }
        .frame(width: 180, height: 94)
        // The welcome's light breathes and its laptop follows the pointer; this one does neither.
        .environment(\.stillFrame, true)
        .environment(Pointer())
        .accessibilityHidden(true)
    }
}
