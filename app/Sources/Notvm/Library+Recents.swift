import Foundation

/// Which machines the palette offers first.
enum RecentMachines {
    /// The selected machine first, then the others by when they were last started, newest first. Machines never started
    /// keep the order they came in, after those that were.
    static func order(_ machines: [Machine], selected: UUID?) -> [Machine] {
        let rest = machines.enumerated().filter { $0.element.id != selected }.sorted { a, b in
            switch (a.element.lastStarted, b.element.lastStarted) {
            case let (x?, y?): x != y ? x > y : a.offset < b.offset
            case (_?, nil): true
            case (nil, _?): false
            case (nil, nil): a.offset < b.offset
            }
        }.map(\.element)
        return machines.filter { $0.id == selected } + rest
    }
}
