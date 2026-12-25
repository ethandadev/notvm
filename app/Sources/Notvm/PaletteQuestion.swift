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

    /// The machine the answer names: the one whose page is open, else one that is running, else the first.
    static func machine(of machines: [Machine], open: Machine?, running: Set<UUID>) -> Machine? {
        open ?? machines.first { running.contains($0.id) } ?? machines.first
    }

    /// What `machine` takes itself for, said so that it is true of it.
    static func belief(of machine: Machine) -> String {
        // A name without end would push the end of the sentence out of sight.
        let name = machine.name.count > 48 ? machine.name.prefix(24) + "…" + machine.name.suffix(16) : machine.name[...]
        // macOS runs on Apple's framework, which passes it off as no other maker's laptop.
        if machine.system == .macos {
            return String(localized: "“\(String(name))” thinks it’s a Mac, and on a Mac it’s doing a great job.")
        }
        // A file of the person's own names the hardware, and it is not read for this.
        if machine.advanced.profile != nil {
            return String(localized: "“\(String(name))” thinks it’s a real laptop, and it’s doing a great job.")
        }
        // As the guest is told: the name typed for it, its model's, or notvm's own.
        let laptop = Identity.clean(machine.identity?.product) ?? Model.named(machine.identity?.model)?.id
            ?? "ThinkPad X1 Carbon"
        // "An ASUS" and "an HP", by how they are said.
        if laptop.hasPrefix("HP ") || "AEIO".contains(laptop.prefix(1)) {
            return String(localized: "“\(String(name))” thinks it’s an \(laptop), and it’s doing a great job.")
        }
        return String(localized: "“\(String(name))” thinks it’s a \(laptop), and it’s doing a great job.")
    }
}
