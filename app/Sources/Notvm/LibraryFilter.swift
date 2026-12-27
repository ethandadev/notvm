import Foundation

/// How a machine is, in the words the sidebar uses for it and the filter looks for.
enum MachineState: String, CaseIterable {
    case running, paused, suspended, off, template

    init(running: Bool, paused: Bool, suspended: Bool, template: Bool) {
        if running {
            self = paused ? .paused : .running
        } else if template {
            self = .template
        } else {
            self = suspended ? .suspended : .off
        }
    }

    /// As the secondary line of a sidebar row says it.
    var title: String {
        switch self {
        case .running: String(localized: "Running")
        case .paused: String(localized: "Paused")
        case .suspended: String(localized: "Suspended")
        case .off: String(localized: "Off")
        case .template: String(localized: "Template")
        }
    }

    /// `title`, or that it is being suspended: a machine that is being saved is paused, and the header's word is this.
    func said(suspending: Bool) -> String {
        suspending ? String(localized: "Suspending…") : title
    }
}

/// Which machines a typed filter leaves in the sidebar. Pure, so that it can be tested without a window.
enum LibraryFilter {
    /// Lowercase, without accents, so that “cafe” finds “Café”.
    static func fold(_ text: String) -> String {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: .current)
    }

    /// The words of a query. Blank ones are none, and a query of none matches everything.
    static func words(_ query: String) -> [String] {
        fold(query).split(whereSeparator: \.isWhitespace).map(String.init)
    }

    /// Whether every word of `query` is in the name, the system, a tag, the state (by its English word or the one the
    /// app shows) or the notes. “win run” finds the running Windows machine, not a running Linux one or an off Windows
    /// one.
    static func matches(_ query: String, name: String, system: String, tags: [String] = [], state: MachineState,
                        notes: String? = nil) -> Bool {
        let fields = ([name, system, state.rawValue, state.title] + tags).map(fold)
        let rest = words(query).filter { word in !fields.contains { $0.contains(word) } }
        // Notes can be long, and this runs for each letter typed: they are folded only for a word not yet found.
        guard !rest.isEmpty, let notes else { return rest.isEmpty }
        let folded = fold(notes)
        return rest.allSatisfy { folded.contains($0) }
    }

    static func filter(_ machines: [Machine], query: String, state: (Machine) -> MachineState) -> [Machine] {
        guard !words(query).isEmpty else { return machines }
        return machines.filter {
            matches(query, name: $0.name, system: $0.system.rawValue, tags: $0.tags ?? [], state: state($0),
                    notes: $0.notes)
        }
    }
}
