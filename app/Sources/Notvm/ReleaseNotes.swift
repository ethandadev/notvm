import Foundation
import SwiftUI

/// A release's notes, read from their markdown: headings, lists, quotes, tables and code. Nothing is fetched for them,
/// pictures and HTML are left out, and only https links are kept, to be opened when clicked.
enum ReleaseNotes {
    struct Block: Equatable {
        enum Kind: Equatable {
            case heading(Int), paragraph, code, quote, rule
            /// `marker` is empty for more of the same item.
            case item(marker: String, depth: Int)
        }

        let kind: Kind
        var text: AttributedString
    }

    /// Longer notes are cut off: the page on GitHub has the rest.
    static let longest = 20_000

    static func blocks(_ markdown: String) -> [Block] {
        let source = withoutHTML(markdown.count > longest ? String(markdown.prefix(longest)) + "…" : markdown)
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .full, failurePolicy: .returnPartiallyParsedIfPossible)
        guard let parsed = try? AttributedString(markdown: source, options: options) else {
            return [Block(kind: .paragraph, text: AttributedString(source))]
        }
        var blocks: [Block] = []
        var last: Int?
        var lastCell: Int?
        var lastItem: Int?
        for run in parsed.runs {
            // The parts of a block, innermost first.
            let parts = run.presentationIntent?.components ?? []
            // A table's cells make a row between them; everything else is a block of its own.
            let row = parts.first { part in
                switch part.kind {
                case .tableRow, .tableHeaderRow: true
                default: false
                }
            }
            let identity = row?.identity ?? parts.first?.identity
            let cell = parts.first?.identity
            var piece = safe(run, of: parsed)
            if let identity, identity == last, !blocks.isEmpty {
                if row != nil, cell != lastCell { piece = AttributedString("  ·  ") + piece }
                blocks[blocks.count - 1].text.append(piece)
                lastCell = cell
                continue
            }
            (last, lastCell) = (identity, cell)
            var kind = Block.Kind.paragraph
            var item: Int?
            var ordered = false
            var depth = 0
            var number = 1
            for part in parts {
                switch part.kind {
                case .header(let level): kind = .heading(level)
                case .codeBlock: kind = .code
                case .thematicBreak: kind = .rule
                case .blockQuote: if kind == .paragraph { kind = .quote }
                case .listItem(let ordinal): if item == nil { (item, number) = (part.identity, ordinal) }
                case .orderedList:
                    if depth == 0 { ordered = true }
                    depth += 1
                case .unorderedList: depth += 1
                default: break
                }
            }
            if let item {
                kind = .item(marker: item == lastItem ? "" : ordered ? "\(number)." : "•", depth: max(depth, 1))
                lastItem = item
            }
            if kind == .code { piece = AttributedString(String(piece.characters).trimmingCharacters(in: .newlines)) }
            blocks.append(Block(kind: kind, text: piece))
        }
        return blocks
    }

    /// A run with nothing but its emphasis and, when it is a secure one, its link.
    private static func safe(_ run: AttributedString.Runs.Run, of text: AttributedString) -> AttributedString {
        var piece = AttributedString(String(text[run.range].characters))
        var emphasis = run.inlinePresentationIntent ?? []
        // A line break in the middle of a paragraph is a space, as on the release page.
        if emphasis.contains(.softBreak) { piece = AttributedString(" ") }
        emphasis.subtract([.inlineHTML, .blockHTML, .softBreak])
        if !emphasis.isEmpty { piece.inlinePresentationIntent = emphasis }
        if let link = run.link, link.scheme?.lowercased() == "https" { piece.link = link }
        return piece
    }

    /// The markdown without the HTML that GitHub would show as such and this would show as words. Code is left as it is.
    private static func withoutHTML(_ markdown: String) -> String {
        let code = #"```[\s\S]*?```|~~~[\s\S]*?~~~|(`+)[^`\n]*?\2"#
        // A comment that is never closed runs to the end. Matching it so is what keeps this to one pass: each of many
        // would otherwise be followed to the end in search of its close.
        let html = #"<!--(?:[\s\S]*?-->|[\s\S]*)|<br\s*/?>|</?[A-Za-z][A-Za-z0-9-]*(?:\s[^<>]*)?/?>"#
        guard let pattern = try? NSRegularExpression(pattern: "(\(code))|(\(html))") else { return markdown }
        let source = markdown as NSString
        var out = ""
        var from = 0
        for match in pattern.matches(in: markdown, range: NSRange(location: 0, length: source.length)) {
            out += source.substring(with: NSRange(location: from, length: match.range.location - from))
            let found = source.substring(with: match.range)
            if match.range(at: 1).location != NSNotFound {
                out += found
            } else if found.lowercased().hasPrefix("<br") {
                out += "\n"
            }
            from = match.range.location + match.range.length
        }
        return out + source.substring(from: from)
    }
}

struct ReleaseNotesView: View {
    let blocks: [ReleaseNotes.Block]

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                view(block)
            }
        }
        .textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
        // Opened only when clicked, and only if secure.
        .environment(\.openURL, OpenURLAction { $0.scheme?.lowercased() == "https" ? .systemAction : .discarded })
    }

    @ViewBuilder private func view(_ block: ReleaseNotes.Block) -> some View {
        switch block.kind {
        case .heading(let level):
            Text(block.text).font(level <= 2 ? .headline : .subheadline.bold()).accessibilityAddTraits(.isHeader)
        case .paragraph:
            Text(block.text).fixedSize(horizontal: false, vertical: true)
        case .item(let marker, let depth):
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(marker).foregroundStyle(.secondary).frame(width: 16, alignment: .trailing)
                Text(block.text).fixedSize(horizontal: false, vertical: true)
            }
            .padding(.leading, CGFloat(depth - 1) * 18)
        case .code:
            Text(block.text)
                .font(.system(.callout, design: .monospaced))
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.quaternary.opacity(0.6), in: .rect(cornerRadius: Corner.inner))
                .contrastEdge(.rect(cornerRadius: Corner.inner))
        case .quote:
            Text(block.text)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.leading, 12)
                .overlay(alignment: .leading) { RoundedRectangle(cornerRadius: 1.5).fill(.quaternary).frame(width: 3) }
        case .rule:
            Divider()
        }
    }
}
