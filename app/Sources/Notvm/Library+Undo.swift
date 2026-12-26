import AppKit
import Observation

/// A machine taken off the list, as it was, so that taking it off can be undone.
struct RemovedMachine: Equatable {
    let machine: Machine
    let index: Int

    /// Whether its disk is still there to be listed again: not one that went to the Trash, and a kind the list takes.
    var canBeRestored: Bool {
        FileManager.default.fileExists(atPath: machine.disk)
            && ["img", "raw", "ndisk"].contains(URL(fileURLWithPath: machine.disk).pathExtension.lowercased())
    }
}

extension Library {
    /// Take a machine off the list, keeping its disk, and say what it was so that it can be put back. Nil when it was
    /// not taken off (it is running, or its disk is being worked on).
    func removeKeepingDisk(_ id: UUID) -> RemovedMachine? {
        guard let index = machines.firstIndex(where: { $0.id == id }) else { return nil }
        let machine = machines[index]
        remove(id)
        guard !machines.contains(where: { $0.id == id }) else { return nil }
        lastRemoved = RemovedMachine(machine: machine, index: index)
        TakenOff.machines.append(machine)
        return lastRemoved
    }

    /// List a removed machine again, in its place, as it was and under the same number, so that what is keyed by the
    /// number (the ssh host key's name) still fits. Returns that number.
    @discardableResult
    func restore(_ removed: RemovedMachine) -> UUID? {
        guard removed.canBeRestored, reinsert(removed.machine, at: removed.index) else { return nil }
        // An older one put back by its notice leaves the last one where it is.
        if lastRemoved?.machine.id == removed.machine.id { lastRemoved = nil }
        // Listed again, what it has is what the list says now.
        TakenOff.machines.removeAll { $0.id == removed.machine.id }
        return removed.machine.id
    }

    /// Whether there is a removed machine that can be listed again.
    var canPutBack: Bool {
        guard let lastRemoved, lastRemoved.canBeRestored else { return false }
        return !machines.contains { $0.id == lastRemoved.machine.id || $0.disk == lastRemoved.machine.disk }
    }

    /// List the last removed machine again and go to it, taking away the notice that offered the same.
    func putBackLastRemoved() {
        guard let removed = lastRemoved, let id = restore(removed) else { return }
        Notices.shared.withdrawUndo(of: id)
        page = .machine(id)
    }
}

/// A short message at the foot of the window, with what can be done about it.
struct Notice: Identifiable, Equatable {
    struct Action: Equatable {
        let title: String
        let perform: @MainActor () -> Void
        static func == (a: Action, b: Action) -> Bool { a.title == b.title }
    }

    /// Why a notice is being kept past its time.
    enum Hold: Hashable { case pointer, sharing, keyboard }

    let id = UUID()
    let text: String
    let symbol: String
    var actions: [Action] = []
    /// A small picture of what the notice is about, in place of the symbol.
    var picture: NSImage?
    /// The file of that picture, which can be dragged elsewhere and shared.
    var file: URL?
    /// Said after the rest, to someone who hears the notice.
    var spokenAfter: String?

    var action: Action? { actions.first }

    /// What VoiceOver is told: the words, what can be done about them, and where else that is.
    var spoken: String {
        ([text] + actions.map(\.title) + [spokenAfter].compactMap { $0 }).joined(separator: ". ")
    }
}

/// What the window says for a few seconds after something is done: that a snapshot was taken, that a machine was
/// taken off the list and can be put back.
@MainActor
@Observable
final class Notices {
    static let shared = Notices()

    private(set) var items: [Notice] = []
    /// How many are shown at once. Tests, which post side by side into `shared`, keep them all.
    @ObservationIgnored var most = 3
    /// Whether a notice goes by itself once its time is up. Tests turn it off for `shared`, where they look for one
    /// after work that can take any length of time.
    @ObservationIgnored var lapses = true
    @ObservationIgnored private var timers: [UUID: Task<Void, Never>] = [:]
    @ObservationIgnored private var waits: [UUID: Duration] = [:]
    @ObservationIgnored private var holds: [UUID: Set<Notice.Hold>] = [:]
    @ObservationIgnored private var endings: [UUID: () -> Void] = [:]
    /// The notice that offers to put a machine back, by the machine.
    @ObservationIgnored private var undos: [UUID: UUID] = [:]
    /// Whether VoiceOver is on, which needs longer to reach a notice's buttons; tests say.
    @ObservationIgnored var voiceOverOn: () -> Bool = { NSWorkspace.shared.isVoiceOverEnabled }

    /// How long a notice with something to do stays, and one without.
    nonisolated static let withAction: Duration = .seconds(8)
    nonisolated static let plain: Duration = .seconds(4)
    /// The least one with something to do stays while VoiceOver is on.
    nonisolated static let heard: Duration = .seconds(30)

    @discardableResult
    func post(_ text: String, symbol: String = "checkmark.circle", action: Notice.Action? = nil,
              lasting: Duration? = nil) -> UUID {
        post(Notice(text: text, symbol: symbol, actions: action.map { [$0] } ?? []), lasting: lasting)
    }

    /// Show `notice`. `ending` runs once it has gone, however it went.
    @discardableResult
    func post(_ notice: Notice, lasting: Duration? = nil, ending: (() -> Void)? = nil) -> UUID {
        items.append(notice)
        let usual = lasting ?? (notice.actions.isEmpty ? Self.plain : Self.withAction)
        // Also over a time asked for: it takes that long to find the button by ear.
        waits[notice.id] = !notice.actions.isEmpty && voiceOverOn() ? max(usual, Self.heard) : usual
        endings[notice.id] = ending
        // Not more than a few at once: the oldest give way.
        // One being looked at or shared is passed over.
        while items.count > most { dismiss((items.dropLast().first { holds[$0.id] == nil } ?? items[0]).id) }
        count(notice.id)
        return notice.id
    }

    /// Start the time a notice stays.
    private func count(_ id: UUID) {
        guard lapses, let wait = waits[id] else { return }
        timers[id] = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            self?.dismiss(id)
        }
    }

    /// How long a notice stays once nothing keeps it.
    func wait(of id: UUID) -> Duration? { waits[id] }

    /// Keep a notice while it is being looked at or used.
    func hold(_ id: UUID, for reason: Notice.Hold) {
        guard waits[id] != nil else { return }
        holds[id, default: []].insert(reason)
        timers.removeValue(forKey: id)?.cancel()
    }

    /// Let go of it: once nothing keeps it, it has its whole time again.
    func release(_ id: UUID, for reason: Notice.Hold) {
        guard holds[id]?.remove(reason) != nil, holds[id]?.isEmpty == true else { return }
        holds[id] = nil
        count(id)
    }

    func dismiss(_ id: UUID) {
        timers.removeValue(forKey: id)?.cancel()
        (waits[id], holds[id]) = (nil, nil)
        items.removeAll { $0.id == id }
        endings.removeValue(forKey: id)?()
    }

    /// Run what a notice offers, the first thing unless another is named, and take the notice away.
    func perform(_ notice: Notice, _ action: Notice.Action? = nil) {
        dismiss(notice.id)
        (action ?? notice.action)?.perform()
    }

    /// The offer to put a removed machine back, which stands for about eight seconds.
    @discardableResult
    func offerUndo(of removed: RemovedMachine, in library: Library, lasting: Duration? = nil) -> UUID? {
        guard removed.canBeRestored else { return nil }
        let name = removed.machine.name
        let action = Notice.Action(title: String(localized: "Undo")) { [weak library] in
            guard let library, let id = library.restore(removed) else { return }
            library.page = .machine(id)
        }
        var notice = Notice(text: String(localized: "Removed “\(name)” from the list"), symbol: "minus.circle",
                            actions: [action])
        notice.spokenAfter = String(localized: "Also in the Edit menu")
        let id = post(notice, lasting: lasting)
        undos[removed.machine.id] = id
        return id
    }

    /// Take away the offer to put a machine back, once it has been by other means.
    func withdrawUndo(of machine: UUID) {
        if let id = undos.removeValue(forKey: machine) { dismiss(id) }
    }
}
