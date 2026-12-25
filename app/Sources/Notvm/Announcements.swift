import SwiftUI

/// What VoiceOver is told of things that change by themselves, which someone who cannot see the window would otherwise
/// not learn of. Never a percentage or a time. Downloads that finish or fail, and restarts, speak for themselves.
enum Announcements {
    /// How one machine stands, as far as a change of it is worth saying.
    struct Standing: Equatable {
        var name: String
        var state: MachineState
        var activity: String?
        var suspending = false
        var restarting = false
    }

    /// What is to be said of the change from `old` to `new`, by name. Nothing of a machine that was not there before,
    /// which covers the first look, nor of one being restarted. With `roundSaid`, Suspend All says whom it is saving.
    static func sentences(from old: [UUID: Standing], to new: [UUID: Standing], roundSaid: Bool = false) -> [String] {
        new.sorted { $0.value.name.localizedStandardCompare($1.value.name) == .orderedAscending }
            .compactMap { id, now in
                guard let before = old[id], !before.restarting, !now.restarting else { return nil }
                if before.state != now.state { return String(localized: "\(now.name): \(now.state.title)") }
                if now.suspending && !before.suspending {
                    return roundSaid ? nil : String(localized: "\(now.name): Suspending…")
                }
                if before.activity == nil, let activity = now.activity {
                    return String(localized: "\(now.name): \(activity)")
                }
                return nil
            }
    }

    /// The entries of `new` that `old` did not have, as often as there are more of them.
    static func added(_ new: [String], to old: [String]) -> [String] {
        var left = old
        return new.filter { entry in
            guard let place = left.firstIndex(of: entry) else { return true }
            left.remove(at: place)
            return false
        }
    }

    /// The end of a check for updates or of an install. An offer is news only when it comes of looking, not when a
    /// download of it is called off.
    static func result(of phase: Updater.Phase, after old: Updater.Phase) -> String? {
        switch phase {
        case .upToDate: String(localized: "notvm is up to date")
        case .offered(let offer) where old == .checking || old == .idle:
            String(localized: "notvm \(offer.release.version.description) is available")
        case .installed(let release): String(localized: "notvm \(release.version.description) is installed")
        case .failed(let why, _): why
        default: nil
        }
    }

    /// Each ending as a sentence, with one full stop between them and not two.
    static func joined(_ sentences: [String]) -> String {
        sentences.map { sentence in sentence.last.map { ".?!…".contains($0) } == true ? sentence : sentence + "." }
            .joined(separator: " ")
    }

    /// The banners already spoken in this run: a machine's page is built again on every visit.
    @MainActor private static var spoken: Set<String> = []

    /// Whether this is the first time this run that a machine's banner of this kind is to be spoken.
    @MainActor static func firstTime(_ kind: String, of machine: UUID) -> Bool {
        spoken.insert("\(machine.uuidString) \(kind)").inserted
    }

    /// Speak of it again the next time: what was dismissed has come back as news.
    @MainActor static func forget(_ kind: String, of machine: UUID) {
        spoken.remove("\(machine.uuidString) \(kind)")
    }

    /// Say all of it at once: one announcement after another would cut the first short.
    @MainActor static func say(_ sentences: [String]) {
        guard !sentences.isEmpty else { return }
        AccessibilityNotification.Announcement(joined(sentences)).post()
    }
}

/// Watches the library for changes to speak of. On the main window's content.
struct SpokenChanges: ViewModifier {
    @Environment(Library.self) private var library
    /// How the machines stood when last looked at; nil until those found running at launch are known.
    @State private var last: [UUID: Announcements.Standing]?

    private var now: [UUID: Announcements.Standing] {
        Dictionary(library.machines.map { machine in
            (machine.id, Announcements.Standing(
                name: machine.name,
                state: MachineState(running: library.running.contains(machine.id),
                                    paused: library.statuses[machine.id]?.paused == true,
                                    suspended: library.isSuspended(machine), template: machine.template == true),
                activity: library.activity[machine.id], suspending: library.suspending.contains(machine.id),
                restarting: library.restarts[machine.id] != nil))
        }, uniquingKeysWith: { first, _ in first })
    }

    func body(content: Content) -> some View {
        content
            .task {
                await library.looked()
                last = now
            }
            .onChange(of: now) { _, new in
                guard let old = last else { return }
                last = new
                Announcements.say(Announcements.sentences(from: old, to: new, roundSaid: library.suspendingAllAt != nil))
            }
            .onChange(of: library.working) { old, new in Announcements.say(Announcements.added(new, to: old)) }
            .onChange(of: library.suspendingAllAt) { _, name in
                if let name { Announcements.say([String(localized: "Suspending “\(name)”…")]) }
            }
            .onChange(of: Updater.shared.phase) { old, phase in
                Announcements.say(Announcements.result(of: phase, after: old).map { [$0] } ?? [])
            }
    }
}
