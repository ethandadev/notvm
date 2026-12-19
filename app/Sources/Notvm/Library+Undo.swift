import Foundation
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
        return RemovedMachine(machine: machine, index: index)
    }

    /// List a removed machine again, in its place, with the settings it had. It gets a number of its own, since what
    /// the app kept under the old one went when it was removed. Returns that number.
    @discardableResult
    func restore(_ removed: RemovedMachine) -> UUID? {
        guard removed.canBeRestored, let id = add(disk: URL(fileURLWithPath: removed.machine.disk)) else { return nil }
        var machine = removed.machine
        machine.id = id
        update(machine)
        if let at = machines.firstIndex(where: { $0.id == id }), at != removed.index {
            move(IndexSet(integer: at), to: min(removed.index, at))
        }
        return id
    }
}

/// A short message at the foot of the window, with at most one thing to do about it.
struct Notice: Identifiable, Equatable {
    struct Action: Equatable {
        let title: String
        let perform: @MainActor () -> Void
        static func == (a: Action, b: Action) -> Bool { a.title == b.title }
    }

    let id = UUID()
    let text: String
    let symbol: String
    var action: Action?
}

/// What the window says for a few seconds after something is done: that a snapshot was taken, that a machine was
/// taken off the list and can be put back.
@MainActor
@Observable
final class Notices {
    static let shared = Notices()

    private(set) var items: [Notice] = []
    @ObservationIgnored private var timers: [UUID: Task<Void, Never>] = [:]

    /// How long a notice with something to do stays, and one without.
    nonisolated static let withAction: Duration = .seconds(8)
    nonisolated static let plain: Duration = .seconds(4)

    @discardableResult
    func post(_ text: String, symbol: String = "checkmark.circle", action: Notice.Action? = nil,
              lasting: Duration? = nil) -> UUID {
        let notice = Notice(text: text, symbol: symbol, action: action)
        items.append(notice)
        // Not more than a few at once: the oldest give way.
        while items.count > 3 { dismiss(items[0].id) }
        let wait = lasting ?? (action == nil ? Self.plain : Self.withAction)
        timers[notice.id] = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            self?.dismiss(notice.id)
        }
        return notice.id
    }

    func dismiss(_ id: UUID) {
        timers.removeValue(forKey: id)?.cancel()
        items.removeAll { $0.id == id }
    }

    /// Run what a notice offers, and take the notice away.
    func perform(_ notice: Notice) {
        dismiss(notice.id)
        notice.action?.perform()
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
        return post(String(localized: "Removed “\(name)” from the list"), symbol: "minus.circle", action: action,
                    lasting: lasting)
    }
}
