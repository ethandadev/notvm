import SwiftUI

extension Downloads {
    /// All that is coming in, together.
    struct Overall: Equatable {
        /// The short names of what is coming, in order.
        let names: [String]
        /// Of all the bytes together, when any of the sizes are known.
        let percent: Int?
        /// Nothing is still coming: what came is being checked.
        let checking: Bool

        /// What VoiceOver says of it.
        var words: String {
            if names.count > 1 {
                guard let percent else { return String(localized: "Downloading \(names.count) installers") }
                return String(localized: "Downloading \(names.count) installers, \(percent) percent")
            }
            let name = names.first ?? ""
            if checking { return String(localized: "Checking \(name)") }
            guard let percent else { return String(localized: "Downloading \(name)") }
            return String(localized: "Downloading \(name), \(percent) percent")
        }
    }
}

/// The percent and a small ring on the sidebar's way to the installers, while something comes in.
struct DownloadIndicator: View {
    @Environment(\.accessibilityReduceMotion) private var still
    let overall: Downloads.Overall

    var body: some View {
        HStack(spacing: 5) {
            if let percent = overall.percent {
                Text(Double(percent) / 100, format: .percent.precision(.fractionLength(0)))
                    .font(.caption).monospacedDigit().foregroundStyle(.secondary)
            }
            ZStack {
                Circle().stroke(.quaternary, lineWidth: 2.5)
                Circle()
                    .trim(from: 0, to: Double(overall.percent ?? 25) / 100)
                    .stroke(.tint, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
            .frame(width: 12, height: 12)
            .animation(.moves(still: still), value: overall.percent)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(overall.words)
    }
}

/// The downloads under way, as cards where the machines they become will be.
struct DownloadCards: View {
    @Environment(\.accessibilityReduceMotion) private var still
    @Environment(Library.self) private var library
    /// The sides the cards are held away from, while there are any: room left around nothing is a blank strip.
    var margin: Edge.Set = .all

    var body: some View {
        // Stays when there are none, so that the first card comes in and the last one goes.
        VStack(spacing: 10) {
            ForEach(library.downloads.cards) { card in
                DownloadCard(card: card).transition(.moving(.rise, still: still))
            }
        }
        .padding(library.downloads.cards.isEmpty ? [] : margin, 20)
        .animation(.moves(still: still), value: library.downloads.cards.map(\.id))
    }
}

private struct DownloadCard: View {
    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var still
    let card: Downloads.Card

    private var installer: Installer { card.installer }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: failed ? "exclamationmark.triangle" : "arrow.down.circle")
                    .foregroundStyle(failed ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.headline)
                        // Only the digits of the percent move, and only when it is another whole one.
                        .contentTransition(.numericText(value: Double(percent)))
                        .animation(.moves(still: still), value: percent)
                    Text(detail).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
                buttons
            }
            if case .fetching(let progress) = card.state {
                ProgressView(value: progress.fraction).progressViewStyle(.linear)
                    .accessibilityLabel("Downloading \(installer.shortName)")
                    .accessibilityValue(progress.words)
            }
        }
        .padding(14)
        .background(.quaternary.opacity(0.6), in: .rect(cornerRadius: Corner.panel))
        .contrastEdge(.rect(cornerRadius: Corner.panel))
        .accessibilityElement(children: .contain)
    }

    /// The whole percent that the title says, or 0 where it says none.
    private var percent: Int {
        guard case .fetching(let progress) = card.state, let fraction = progress.fraction else { return 0 }
        return Int(fraction * 100)
    }

    private var failed: Bool { if case .failed = card.state { true } else { false } }

    private var title: String {
        switch card.state {
        case .fetching(let progress):
            guard let fraction = progress.fraction else {
                return String(localized: "\(installer.shortName), downloading")
            }
            let percent = fraction.formatted(.percent.precision(.fractionLength(0)).rounded(rule: .down))
            return String(localized: "\(installer.shortName), downloading \(percent)")
        case .checking: return String(localized: "\(installer.shortName), checking the download")
        case .failed: return String(localized: "Could not download \(installer.shortName)")
        case .finding, .offered: return String(localized: "\(installer.shortName), looking up the download")
        }
    }

    private var detail: String {
        switch card.state {
        case .fetching(let progress): progress.words
        case .checking: Downloads.checkingWords(installer)
        case .failed(let why): why
        case .finding, .offered: String(localized: "Looking up the newest installer…")
        }
    }

    @ViewBuilder private var buttons: some View {
        if failed {
            Button("Try Again") { library.downloads.retry(installer, into: library) }
                .accessibilityLabel("Try Again for \(installer.shortName)")
            Button("Dismiss") { library.downloads.cancel(installer) }
                .accessibilityLabel("Dismiss \(installer.shortName)")
        } else {
            Button("Show") { library.page = .installers }
                .accessibilityLabel("Show \(installer.shortName) in Get an Installer")
            Button("Cancel") { library.downloads.cancel(installer) }
                .accessibilityLabel("Cancel \(installer.shortName)")
        }
    }
}
