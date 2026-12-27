import Foundation

/// What has been said of a machine's 3D in this run of it, so that each thing is said once.
struct GraphicsTrouble: Equatable {
    /// The most programs named in one run: a system in trouble should not fill the window with news of it.
    static let mostPrograms = 5

    /// What a machine's log says of its 3D.
    struct Found: Equatable {
        /// The programs have been given all of the Mac's GPU that they get.
        var full = false
        /// Those whose 3D was lost, in the order the log names them.
        var programs: [String] = []
    }

    private var full = false
    /// The programs not to be named again, and how many have been named.
    private var programs: Set<String> = []
    private var named = 0

    /// Read the engine's two complaints out of a log. The system in the machine prints to the same log, so only a line
    /// that begins as the engine's do counts, which one cut in half at the start does not, and a name is made harmless.
    static func found(in console: String) -> Found {
        var found = Found()
        var seen: Set<String> = []
        for line in console.split(whereSeparator: \.isNewline) {
            if line.hasPrefix("[notvm] the guest's programs hold ") {
                found.full = true
            } else if line.hasPrefix("[notvm] virglrenderer: "),
                      let match = line.firstMatch(of: #/context error reported [0-9]+ "([^"]*)"/#) {
                let name = readable(match.1)
                if !name.isEmpty, seen.insert(name).inserted { found.programs.append(name) }
            }
        }
        return found
    }

    /// A program's name without what could change how the words around it read, and no longer than a name is.
    private static func readable(_ name: Substring) -> String {
        let kept = name.unicodeScalars.filter {
            $0.properties.generalCategory != .control && !$0.properties.isBidiControl
        }
        let trimmed = String(String.UnicodeScalarView(kept)).trimmingCharacters(in: .whitespaces)
        return String(trimmed.prefix(40)).trimmingCharacters(in: .whitespaces)
    }

    /// Note what is there without saying it: it is old news.
    mutating func note(_ found: Found) {
        full = found.full
        programs = Set(found.programs)
    }

    /// What of `found` has not been said yet, which counts as said from here on.
    mutating func news(of found: Found) -> Found {
        let new = Found(full: found.full && !full,
                        programs: Array(found.programs.filter { !programs.contains($0) }
                            .prefix(Self.mostPrograms - named)))
        full = full || found.full
        programs.formUnion(new.programs)
        named += new.programs.count
        return new
    }

    /// The words for `news` of the machine called `machine`, or nil when there is none.
    static func words(for news: Found, machine: String) -> String? {
        let list = news.programs.formatted(.list(type: .and))
        if news.full {
            return news.programs.isEmpty
                ? String(localized: """
                    “\(machine)” has used up its 3D memory. Close programs in it that you do not need, then start again \
                    any that stopped drawing.
                    """)
                : String(localized: """
                    “\(machine)” has used up its 3D memory, and these lost their 3D graphics: \(list). Close programs \
                    in it that you do not need, then start them again.
                    """)
        }
        guard let program = news.programs.first else { return nil }
        return news.programs.count == 1
            ? String(localized: """
                “\(program)” in “\(machine)” lost its 3D graphics and may stop drawing. Start that program again. If it \
                is the desktop itself, log out and in.
                """)
            : String(localized: """
                Programs in “\(machine)” lost their 3D graphics and may stop drawing: \(list). Start them again. If one \
                is the desktop itself, log out and in.
                """)
    }
}

extension Library {
    /// Look for trouble with a running machine's 3D in the end of its log, `console`, and say what is new: in a
    /// notification when the main window is not there to say it, as when the machine's own window is being looked at.
    func lookForGraphicsTrouble(in console: String, of id: UUID) {
        let found = GraphicsTrouble.found(in: console)
        // What a machine that ran before the app was opened printed until now happened some time ago.
        let old = graphicsTrouble[id] == nil && !isStartedHere(id)
        var said = graphicsTrouble[id] ?? GraphicsTrouble()
        defer { graphicsTrouble[id] = said }
        if old { return said.note(found) }
        let news = said.news(of: found)
        guard let machine = machines.first(where: { $0.id == id }),
              let words = GraphicsTrouble.words(for: news, machine: machine.name) else { return }
        if notifyIfUnseen(machine.name, words, id: "\(id.uuidString).graphics") { return }
        Notices.shared.post(words, symbol: "exclamationmark.triangle", action: .init(
            title: String(localized: "Show Console")
        ) { [weak self] in
            MachineTab.show(.console, for: id)
            self?.page = .machine(id)
        }, lasting: .seconds(20))
    }
}
