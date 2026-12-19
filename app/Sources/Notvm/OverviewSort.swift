import Foundation

/// How the overview orders its machines.
enum OverviewSort: String, CaseIterable, Identifiable {
    case library, name, lastUsed, runningFirst, system

    var id: String { rawValue }

    var title: String {
        switch self {
        case .library: String(localized: "Sidebar order")
        case .name: String(localized: "Name")
        case .lastUsed: String(localized: "Last used")
        case .runningFirst: String(localized: "Running first")
        case .system: String(localized: "System")
        }
    }
}

/// A run of machines under one heading of the overview, or under none.
struct OverviewGroup: Identifiable, Equatable {
    var state: MachineState?
    var machines: [Machine]
    var id: String { state?.rawValue ?? "all" }
}

/// Which machines the overview shows, and in what order. Pure, so that it can be tested without a window.
enum OverviewOrder {
    /// Running machines first, then the ones that wait, then those that are off.
    static func rank(_ state: MachineState) -> Int {
        switch state {
        case .running: 0
        case .paused: 1
        case .suspended: 2
        case .off: 3
        case .template: 4
        }
    }

    /// What the search field leaves. Tags are searched as part of the name, by the sidebar's own matcher.
    static func filter(_ machines: [Machine], query: String, state: (Machine) -> MachineState) -> [Machine] {
        guard !LibraryFilter.words(query).isEmpty else { return machines }
        return machines.filter {
            let name = ([$0.name] + ($0.tags ?? [])).joined(separator: " ")
            return LibraryFilter.matches(query, name: name, system: $0.system.rawValue, state: state($0))
        }
    }

    /// `machines` in the order of `sort`, pinned ones first, and in groups by state when `grouped`. Machines that tie keep
    /// the order they came in.
    static func arrange(_ machines: [Machine], by sort: OverviewSort, grouped: Bool,
                        state: (Machine) -> MachineState) -> [OverviewGroup] {
        func sorted(_ list: [Machine]) -> [Machine] {
            let indexed = Array(list.enumerated())
            return indexed.sorted { a, b in
                let (x, y) = (a.element, b.element)
                if (x.pinned == true) != (y.pinned == true) { return x.pinned == true }
                if let order = compare(x, y, by: sort, state: state) { return order }
                return a.offset < b.offset
            }.map(\.element)
        }
        guard grouped else { return [OverviewGroup(state: nil, machines: sorted(machines))] }
        return MachineState.allCases
            .sorted { rank($0) < rank($1) }
            .compactMap { group in
                let members = machines.filter { state($0) == group }
                return members.isEmpty ? nil : OverviewGroup(state: group, machines: sorted(members))
            }
    }

    /// Whether `x` goes before `y` for `sort`, or nil when the sort cannot tell them apart.
    private static func compare(_ x: Machine, _ y: Machine, by sort: OverviewSort,
                                state: (Machine) -> MachineState) -> Bool? {
        func byName() -> Bool? {
            switch x.name.localizedStandardCompare(y.name) {
            case .orderedAscending: true
            case .orderedDescending: false
            case .orderedSame: nil
            }
        }
        switch sort {
        case .library:
            return nil
        case .name:
            return byName()
        case .lastUsed:
            switch (x.lastStarted, y.lastStarted) {
            case let (a?, b?): return a != b ? a > b : byName()
            case (_?, nil): return true
            case (nil, _?): return false
            case (nil, nil): return byName()
            }
        case .runningFirst:
            let (a, b) = (rank(state(x)), rank(state(y)))
            return a != b ? a < b : byName()
        case .system:
            let (a, b) = (x.system.rawValue, y.system.rawValue)
            return a != b ? a.localizedStandardCompare(b) == .orderedAscending : byName()
        }
    }
}
