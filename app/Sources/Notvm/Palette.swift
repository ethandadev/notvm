import SwiftUI

/// Finding a command by typing a little of it.
enum PaletteSearch {
    /// The places in `titles` of those the query finds, best first and otherwise in their own order. Every word of the
    /// query has to be in a title; or the query is the first letters of the title's words. `tags` are those of the
    /// machine each title is about, which find it too, after what its title finds.
    static func matches(_ query: String, in titles: [String], tags: [[String]] = []) -> [Int] {
        let wanted = words(query)
        guard !wanted.isEmpty else { return Array(titles.indices) }
        let joined = wanted.joined()
        let ranked: [(rank: Int, place: Int)] = titles.enumerated().compactMap { place, title in
            let have = words(title)
            let whole = have.joined()
            if whole.hasPrefix(joined) { return (0, place) }
            if wanted.allSatisfy({ word in have.contains { $0.hasPrefix(word) } }) { return (1, place) }
            if wanted.allSatisfy({ whole.contains($0) }) { return (2, place) }
            if have.compactMap(\.first).map(String.init).joined().hasPrefix(joined) { return (3, place) }
            let tagged = tags.indices.contains(place) ? tags[place].map { words($0).joined() } : []
            if !tagged.isEmpty, wanted.allSatisfy({ word in ([whole] + tagged).contains { $0.contains(word) } }) {
                return (4, place)
            }
            return nil
        }
        return ranked.sorted { ($0.rank, $0.place) < ($1.rank, $1.place) }.map(\.place)
    }

    /// "1 result", "3 results": an attributed string, because the inflection is markdown that a plain String keeps as typed.
    static func resultCount(_ count: Int) -> AttributedString {
        AttributedString(localized: "^[\(count) result](inflect: true)")
    }

    /// Whether the number of results is shown: not with nothing typed, nor beside the question the palette answers itself.
    static func showsCount(_ query: String, asked: Bool) -> Bool { !query.isEmpty && !asked }

    /// Words as they are compared: lower case, without accents, and with "Wi-Fi" as one.
    private static func words(_ text: String) -> [String] {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: .current)
            .replacingOccurrences(of: "-", with: "")
            .split { !$0.isLetter && !$0.isNumber }
            .map(String.init)
    }
}

extension Library {
    /// Show the palette, noting what has the keyboard. With the large preview up, what had it before the preview is
    /// kept.
    func openPalette(from responder: NSResponder? = NSApp?.keyWindow?.firstResponder) {
        guard !showingPalette else { return }
        if previewing == nil {
            // What is typed into a field is typed into the window's one editor, which goes elsewhere: keep the field.
            if let editor = responder as? NSTextView, editor.isFieldEditor {
                keyboardWasAt = editor.delegate as? NSView
            } else {
                keyboardWasAt = responder
            }
        }
        ClipboardState.shared.look()
        showingPalette = true
    }

    /// Put the palette away and give the keyboard back, unless what it did has taken it elsewhere.
    func closePalette() {
        guard showingPalette else { return }
        showingPalette = false
        let before = page
        // Once the palette has given the keyboard up, and what was chosen in it has run.
        DispatchQueue.main.async { [weak self] in
            // With the preview up, it is for the preview to give back.
            guard let self, !showingPalette, previewing == nil else { return }
            let responder = keyboardWasAt as? NSView
            keyboardWasAt = nil
            // A sheet or a name being typed has the keyboard by now, or is about to.
            guard page == before, SidebarState.shared.renaming == nil, !creating, !adding, !welcoming,
                  reporting == nil, removing == nil, stopping == nil, restartAsked == nil, problem == nil
            else { return }
            responder?.window?.makeFirstResponder(responder)
        }
    }
}

/// Everything the app can do, a few keystrokes away: ⌘K, type, Return.
struct CommandPalette: View {
    @Environment(Library.self) private var library
    @Environment(Connections.self) private var connections: Connections?
    @Environment(\.openSettings) private var openSettings
    @Environment(\.openWindow) private var openWindow
    @State private var query = ""
    @State private var chosen = 0
    @FocusState private var typing: Bool
    /// Where the pointer was when the palette opened. A row that appears under a pointer at rest is not chosen.
    @State private var rested = NSEvent.mouseLocation

    var body: some View {
        let shown = PaletteCommand.shown(PaletteCommand.all(in: library, hooks: hooks), for: query)
        // What Return would do now.
        let current = shown.indices.contains(chosen) ? shown[chosen].title : nil
        // Asked that, it has an answer of its own and says it itself, not that nothing matches.
        let asked = shown.isEmpty && PaletteQuestion.asks(query)
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
                TextField("Search actions and machines", text: $query)
                    .textFieldStyle(.plain)
                    .focused($typing)
                    .accessibilityHint(current.map { Text("Return chooses “\($0)”.") } ?? Text(asked ? "" : "No matches"))
                    .onSubmit { run(shown) }
                    // Nothing else in the palette takes the keyboard, and what is behind it must not. Both ways:
                    // Shift-Tab arrives as a key of its own.
                    .onKeyPress(keys: [.tab, KeyEquivalent("\u{19}")]) { _ in .handled }
                    .onKeyPress(.downArrow) { move(1, among: shown.count) }
                    .onKeyPress(.upArrow) { move(-1, among: shown.count) }
                    .onKeyPress(.escape) {
                        close()
                        return .handled
                    }
                    .accessibilityValue(Text(asked ? AttributedString() : PaletteSearch.resultCount(shown.count)))
                if PaletteSearch.showsCount(query, asked: asked) {
                    Text(PaletteSearch.resultCount(shown.count))
                        .font(.callout.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
            }
            .font(.title3)
            .padding(16)
            Divider()
            if asked {
                PaletteScene()
            } else if shown.isEmpty {
                Text("No action or machine matches that. Try fewer or different words.")
                    .foregroundStyle(.secondary)
                    .padding(24)
            } else {
                list(shown)
            }
        }
        .frame(width: 520)
        // Glass enough to sit over the window, and tinted enough to be read over anything in it.
        .floatingGlass(.rect(cornerRadius: Corner.float), tint: Color(nsColor: .windowBackgroundColor).opacity(0.55))
        .shadow(color: .black.opacity(0.22), radius: 30, y: 16)
        .padding(.top, 70)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .onAppear {
            typing = true
            if case .palette(let words) = library.asked { query = words }
        }
        .onChange(of: query) { chosen = 0 }
        // The focus stays in the field while the arrows move the choice, so VoiceOver is told what is chosen.
        .onChange(of: current) { _, title in
            guard title != nil || !PaletteQuestion.asks(query) else { return }
            AccessibilityNotification.Announcement(title ?? String(localized: "No matches")).post()
        }
        .onExitCommand { close() }
        .accessibilityAddTraits(.isModal)
    }

    private func list(_ shown: [PaletteCommand]) -> some View {
        ScrollViewReader { scroll in
            ScrollView {
                VStack(spacing: 2) {
                    ForEach(Array(shown.enumerated()), id: \.element.id) { place, command in
                        Button {
                            chosen = place
                            run(shown)
                        } label: {
                            HStack(spacing: 12) {
                                Image(systemName: command.symbol).frame(width: 22).accessibilityHidden(true)
                                Text(command.title).lineLimit(1)
                                Spacer()
                                if let shortcut = command.shortcut {
                                    Text(shortcut)
                                        .font(.callout.monospaced())
                                        .foregroundStyle(.secondary)
                                        .accessibilityHidden(true)
                                }
                                if place == chosen {
                                    Image(systemName: "return").foregroundStyle(.secondary).accessibilityHidden(true)
                                }
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .contentShape(.rect)
                            .background(place == chosen ? Color.accentColor.opacity(0.30) : .clear,
                                        in: Capsule(style: .continuous))
                            .overlay {
                                if place == chosen {
                                    Capsule(style: .circular).strokeBorder(Color.accentColor.opacity(0.55), lineWidth: 1)
                                }
                            }
                        }
                        .buttonStyle(.plain)
                        .onContinuousHover { _ in
                            if NSEvent.mouseLocation != rested { chosen = place }
                        }
                        .accessibilityAddTraits(place == chosen ? .isSelected : [])
                        .accessibilityHint(command.shortcut.map { Text("Shortcut \($0)") } ?? Text(""))
                        .id(command.id)
                    }
                }
                .padding(8)
                // Room to scroll the last row clear of the fade.
                .padding(.bottom, 14)
            }
            // The list fades out at its bottom edge rather than being cut off.
            .mask(alignment: .bottom) {
                VStack(spacing: 0) {
                    Rectangle()
                    LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom).frame(height: 14)
                }
            }
            // As tall as what it lists, up to nine rows or so.
            .frame(height: min(CGFloat(shown.count) * 36 + 30, 340))
            .onChange(of: chosen) { _, place in
                if shown.indices.contains(place) { scroll.scrollTo(shown[place].id) }
            }
        }
    }

    private var hooks: PaletteCommand.Hooks {
        PaletteCommand.Hooks(settings: { openSettings() }, window: { openWindow(id: $0) },
                             connections: { connections?.shown = true })
    }

    private func move(_ step: Int, among count: Int) -> KeyPress.Result {
        if count > 0 { chosen = (chosen + step + count) % count }
        return .handled
    }

    private func run(_ shown: [PaletteCommand]) {
        guard shown.indices.contains(chosen) else { return }
        let command = shown[chosen]
        close()
        command.run()
    }

    private func close() {
        library.closePalette()
    }
}
