import SwiftUI

/// What the list and the timeline of snapshots share: when each was made, in what order, and what to call a new one.
enum SnapshotOrder {
    /// When a snapshot was made: the time in the name of one the app made, otherwise when its file was made.
    nonisolated static func date(disk: String, name: String) -> Date? {
        if let parsed = AutoSnapshots.parse(name) { return parsed.date }
        let file = URL(fileURLWithPath: disk + ".snapshots").appendingPathComponent(name)
        let values = try? file.resourceValues(forKeys: [.creationDateKey, .contentModificationDateKey])
        return values?.creationDate ?? values?.contentModificationDate
    }

    /// The names newest first. A snapshot whose time is not known goes last, and ties are told apart by name.
    nonisolated static func newestFirst(_ names: [String], dates: [String: Date]) -> [String] {
        names.sorted { a, b in
            switch (dates[a], dates[b]) {
            case let (x?, y?): x != y ? x > y : a < b
            case (_?, nil): true
            case (nil, _?): false
            case (nil, nil): a < b
            }
        }
    }

    /// Calm words to end a suggested name with.
    static let words = ["harbor", "maple", "lantern", "cedar", "meadow", "ember", "willow", "orchard", "pebble", "linen"]

    /// A name for a snapshot taken at `now`: the day and a word, the first of the words that is not taken. A name's
    /// spaces become dashes when it is saved, so the dashed form is what is compared with `existing`.
    static func suggestedName(now: Date, existing: [String]) -> String {
        let calendar = Calendar(identifier: .gregorian)
        let parts = calendar.dateComponents([.year, .month, .day, .hour], from: now)
        let day = String(format: "%04d-%02d-%02d", parts.year ?? 0, parts.month ?? 0, parts.day ?? 0)
        let start = ((parts.hour ?? 0) + (parts.day ?? 0)) % words.count
        let taken = Set(existing.map { $0.lowercased() })
        for offset in 0..<words.count {
            let name = "\(day)-\(words[(start + offset) % words.count])"
            if !taken.contains(name) { return name }
        }
        // Every word has been used today.
        return (2...).lazy.map { "\(day)-\(words[start])-\($0)" }.first { !taken.contains($0) }!
    }

    /// `date` as time passed, such as “2 hours ago”, or “now” rather than “in 0 seconds”.
    static func relative(_ date: Date, now: Date = .now) -> String {
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .full
        formatter.dateTimeStyle = .named
        formatter.formattingContext = .beginningOfSentence
        return formatter.localizedString(for: date, relativeTo: now)
    }

    /// `date` in full, for a tooltip.
    static func absolute(_ date: Date) -> String {
        date.formatted(date: .complete, time: .standard)
    }

    /// The snapshot a machine was last restored from, remembered here because the command line does not say. It is
    /// only a note: the machine goes on from there as soon as it runs.
    static func restoredKey(_ id: UUID) -> String { "snapshotRestored.\(id.uuidString)" }
}

/// The snapshots as a row of pictures, oldest on the left.
struct SnapshotTimeline: View {
    let names: [String]
    let dates: [String: Date]
    let pictures: [String: NSImage]
    let restored: String?
    let locked: Bool
    let restore: (String) -> Void
    let delete: (String) -> Void
    var edits: (String) -> AnyView = { _ in AnyView(EmptyView()) }

    var body: some View {
        ScrollView(.horizontal) {
            HStack(alignment: .top, spacing: 14) {
                ForEach(Array(SnapshotOrder.newestFirst(names, dates: dates).reversed()), id: \.self) { name in
                    card(name)
                }
            }
            .padding(.vertical, 6)
        }
        .scrollIndicators(.automatic)
        .defaultScrollAnchor(.trailing, for: .initialOffset)
    }

    private func card(_ name: String) -> some View {
        let title = SnapshotsView.title(of: name)
        return VStack(spacing: 4) {
            SnapshotThumbnail(image: pictures[name], size: CGSize(width: 112, height: 70), title: title)
                .overlay(alignment: .topTrailing) {
                    if restored == name {
                        Image(systemName: "arrow.uturn.backward.circle.fill")
                            .symbolRenderingMode(.palette).foregroundStyle(.white, .tint)
                            .padding(3)
                            .help("Where the machine was last restored from")
                            .accessibilityLabel("Last restored from this snapshot")
                    }
                }
            Text(title).font(.caption).lineLimit(1).truncationMode(.middle).frame(width: 112)
            if let date = dates[name] {
                Text(SnapshotOrder.relative(date)).font(.caption2).foregroundStyle(.secondary)
                    .help(SnapshotOrder.absolute(date))
            }
            // What a right click offers, for the keyboard and VoiceOver too.
            Menu { actions(name) } label: {
                Label { Text("Actions for \(title)") } icon: { Image.roundMenuDots }.labelStyle(.iconOnly)
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .buttonBorderShape(.circle)
            .fixedSize()
            .help("Restore or delete this snapshot")
        }
        .contextMenu { actions(name) }
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private func actions(_ name: String) -> some View {
        Button("Restore…") { restore(name) }.disabled(locked)
        edits(name)
        Button("Delete…", role: .destructive) { delete(name) }.disabled(locked)
    }
}
