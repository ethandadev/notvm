import SwiftUI

/// Which snapshot was taken from which, and where each stands in the picture of that.
enum SnapshotTree {
    struct Place: Equatable {
        let name: String
        /// How many snapshots are between it and the first of its line.
        let column: Int
        let row: Int
    }

    /// `names`, oldest first, each to the right of the one it was taken from. The first taken from a snapshot stands on
    /// its row, so that a line of them is straight, and each one after it begins a row of its own below.
    static func places(_ names: [String], parents: [String: String]) -> [Place] {
        var places: [Place] = []
        var seen: Set<String> = []
        var row = 0
        func walk(from root: String) {
            // Without recursion, as a line of snapshots may be long. The next to be placed is at the end.
            var waiting = [(name: root, column: 0)]
            var last = -1
            while let (name, column) = waiting.popLast() {
                guard seen.insert(name).inserted else { continue }
                // Going back to the left, or staying, is another branch.
                if column <= last { row += 1 }
                last = column
                places.append(Place(name: name, column: column, row: row))
                waiting += names.filter { parents[$0] == name }.reversed().map { ($0, column + 1) }
            }
            row += 1
        }
        let known = Set(names)
        for name in names where parents[name].map({ !known.contains($0) }) ?? true { walk(from: name) }
        // Parents that go in a circle leave some with no first above them.
        for name in names where !seen.contains(name) { walk(from: name) }
        return places
    }

    /// Where along the tree it is to open, from 0 at its left end to 1 at its right: with `current` in sight. At this
    /// part of the way along, a card that stands at the same part of the tree is inside any view as wide as a card.
    /// The newest end where no snapshot is the current one.
    static func opening(_ places: [Place], current: String?) -> Double {
        guard let place = places.first(where: { $0.name == current }) else { return 1 }
        let last = places.map(\.column).max() ?? 0
        return last == 0 ? 0 : Double(place.column) / Double(last)
    }

    /// What `notvm snapshot` keeps of one snapshot, or of the folder, as a line of text.
    nonisolated static func line(disk: String, _ path: String) -> String? {
        let file = URL(fileURLWithPath: disk + ".snapshots").appendingPathComponent(path)
        let text = (try? String(contentsOf: file, encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines)
        return text?.isEmpty == false ? text : nil
    }

    /// The one of `names` that `read` means: itself, or one that differs from it only in case. What names a snapshot
    /// that is not there names none.
    nonisolated static func listed(_ read: String?, in names: [String]) -> String? {
        guard let read else { return nil }
        return names.contains(read) ? read : names.first { $0.caseInsensitiveCompare(read) == .orderedSame }
    }

    nonisolated static func parents(disk: String, names: [String]) -> [String: String] {
        names.reduce(into: [:]) { $0[$1] = listed(line(disk: disk, ".state/\($1).parent"), in: names) }
    }

    nonisolated static func notes(disk: String, names: [String]) -> [String: String] {
        names.reduce(into: [:]) { $0[$1] = line(disk: disk, ".state/\($1).note") }
    }

    /// The snapshot the disk comes from now.
    nonisolated static func current(disk: String, names: [String]) -> String? {
        listed(line(disk: disk, ".current"), in: names)
    }
}

/// The snapshots as a tree of pictures, each joined to the one it was taken from.
struct SnapshotTreeView<Actions: View>: View {
    /// Oldest first.
    let names: [String]
    let parents: [String: String]
    let current: String?
    let dates: [String: Date]
    let pictures: [String: NSImage]
    let notes: [String: String]
    @ViewBuilder let actions: (String) -> Actions

    private let cell = CGSize(width: 128, height: 142)
    private let gap = CGSize(width: 24, height: 10)
    private let picture = CGSize(width: 112, height: 70)

    private func origin(_ place: SnapshotTree.Place) -> CGPoint {
        CGPoint(x: CGFloat(place.column) * (cell.width + gap.width), y: CGFloat(place.row) * (cell.height + gap.height))
    }

    var body: some View {
        let places = SnapshotTree.places(names, parents: parents)
        let byName = Dictionary(uniqueKeysWithValues: places.map { ($0.name, $0) })
        let width = places.map { origin($0).x + cell.width }.max() ?? 0
        let height = places.map { origin($0).y + cell.height }.max() ?? 0
        ScrollView(.horizontal) {
            ZStack(alignment: .topLeading) {
                Path { path in
                    for place in places {
                        guard let parent = parents[place.name].flatMap({ byName[$0] }),
                              parent.column < place.column else { continue }
                        let (from, to) = (origin(parent), origin(place))
                        let inset = (cell.width - picture.width) / 2
                        let start = CGPoint(x: from.x + cell.width - inset, y: from.y + picture.height / 2)
                        let end = CGPoint(x: to.x + inset, y: to.y + picture.height / 2)
                        let turn = from.x + cell.width + gap.width / 2
                        path.move(to: start)
                        path.addLine(to: CGPoint(x: turn, y: start.y))
                        path.addLine(to: CGPoint(x: turn, y: end.y))
                        path.addLine(to: end)
                    }
                }
                .stroke(.secondary, lineWidth: 1.5)
                .accessibilityHidden(true)
                ForEach(places, id: \.name) { place in
                    card(place.name)
                        .frame(width: cell.width, height: cell.height, alignment: .top)
                        .offset(x: origin(place).x, y: origin(place).y)
                }
            }
            .frame(width: width, height: height, alignment: .topLeading)
            .padding(.vertical, 6)
        }
        .scrollIndicators(.automatic)
        .defaultScrollAnchor(UnitPoint(x: SnapshotTree.opening(places, current: current), y: 0), for: .initialOffset)
        // Which one is current is read after the tree is first shown, which is when it has to open in its place again.
        .id(current)
    }

    private func card(_ name: String) -> some View {
        let title = SnapshotsView.title(of: name)
        return VStack(spacing: 3) {
            SnapshotThumbnail(image: pictures[name], size: picture, title: title)
            Text(title).font(.caption).lineLimit(1).truncationMode(.middle).help(notes[name] ?? title)
            if current == name {
                Text("Current").font(.caption2.weight(.semibold)).foregroundStyle(.tint)
                    .help("The disk comes from this snapshot")
            } else if let date = dates[name] {
                Text(SnapshotOrder.relative(date)).font(.caption2).foregroundStyle(.secondary)
                    .help(SnapshotOrder.absolute(date))
            }
            Menu { actions(name) } label: {
                Label { Text("Actions for \(title)") } icon: { Image.roundMenuDots }.labelStyle(.iconOnly)
            }
            .menuStyle(.button)
            .menuIndicator(.hidden)
            .buttonBorderShape(.circle)
            .fixedSize()
        }
        .contextMenu { actions(name) }
        .accessibilityElement(children: .contain)
        // The lines are not seen by VoiceOver, so each says where it comes from.
        .accessibilityLabel(parents[name].map { Text("\(title), taken after \(SnapshotsView.title(of: $0))") }
            ?? Text(title))
    }
}
