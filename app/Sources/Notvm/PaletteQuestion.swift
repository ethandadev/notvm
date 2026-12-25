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
}
