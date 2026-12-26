import Foundation
import Observation
import UserNotifications

/// The look at the running machines, once a second, for what the menu bar and a machine's page show: which are busy,
/// and which are to be shut down later.
@MainActor @Observable
final class MenuBarWatch {
    static let shared = MenuBarWatch()

    /// A plan as it is shown. It changes only when what there is to say does.
    struct Shown: Equatable {
        var when: ShutdownPlan.When
        var due: Date?
        var warned: Bool
    }

    private(set) var plans: [UUID: Shown] = [:]
    /// The running machines that are at work, by the rule in `Quiet`.
    private(set) var busy: Set<UUID> = []

    @ObservationIgnored private var kept: [UUID: ShutdownPlan] = [:]
    @ObservationIgnored private var loads: [UUID: Quiet] = [:]
    @ObservationIgnored private var warnings: [UUID: UUID] = [:]
    @ObservationIgnored private var task: Task<Void, Never>?
    /// Whose machines the task looks at.
    @ObservationIgnored private weak var watched: Library?
    /// Says that a machine is about to shut down, with a way to keep it running; tests catch it.
    @ObservationIgnored var warn: @MainActor (MenuBarWatch, Library, Machine) -> Void = { watch, library, machine in
        watch.postWarning(of: machine, in: library)
    }
    /// Takes that back.
    @ObservationIgnored var unwarn: @MainActor (UUID) -> Void = { id in
        guard Bundle.main.bundleIdentifier != nil else { return }
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [id.uuidString + ".shutdown"])
    }

    /// Begin looking. Safe to call again.
    func start(_ library: Library) {
        guard task == nil || watched !== library else { return }
        task?.cancel()
        watched = library
        task = Task { [weak self, weak library] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard !Task.isCancelled, let self, let library else { return }
                self.tick(library)
            }
        }
    }

    /// Shut `id` down as `when` says, instead of whatever was planned for it.
    func shutDownLater(_ id: UUID, _ when: ShutdownPlan.When, in library: Library, now: Date = .now) {
        guard library.running.contains(id) else { return }
        cancel(id)
        // Work already seen counts. Not of one that has gone quiet, which would be warned of at once.
        let seen = loads[id].flatMap { $0.isBusy ? $0 : nil }
        kept[id] = ShutdownPlan(when, now: now, quiet: seen ?? Quiet())
        show(id)
        start(library)
    }

    /// Leave it running.
    func cancel(_ id: UUID) {
        kept[id] = nil
        show(id)
        withdraw(id)
    }

    func tick(_ library: Library, now: Date = .now) {
        var working: Set<UUID> = []
        for machine in library.machines {
            let id = machine.id
            guard library.running.contains(id) else {
                loads[id] = nil
                // One that is being started again has not stopped.
                if kept[id] != nil, library.restarts[id] == nil { cancel(id) }
                continue
            }
            // One being suspended is as good as paused: the button is not pressed on a machine that is being saved.
            let paused = library.statuses[id]?.paused == true || library.suspending.contains(id)
            let load = library.usage[id].map { $0.cores / Double(max(1, machine.cpus)) }
            if let load, !paused {
                var quiet = loads[id] ?? Quiet()
                quiet.add(load: load, now: now)
                loads[id] = quiet
                if quiet.isBusy { working.insert(id) }
            } else {
                loads[id] = nil
            }
            guard var plan = kept[id] else { continue }
            let step = plan.look(load: load, paused: paused,
                                 quietMinutes: machine.notifyWhenQuiet ?? ShutdownPlan.quietMinutes, now: now)
            kept[id] = plan
            show(id)
            switch step {
            case .nothing: break
            case .warn:
                withdraw(id)
                warn(self, library, machine)
            case .withdraw: withdraw(id)
            case .shutDown:
                cancel(id)
                // The power button: the system in the machine shuts itself down. The power is never cut.
                library.shutDown(id)
            }
        }
        // One that was removed from the list.
        for id in kept.keys where !library.machines.contains(where: { $0.id == id }) { cancel(id) }
        if busy != working { busy = working }
    }

    private func show(_ id: UUID) {
        let shown = kept[id].map { Shown(when: $0.when, due: $0.due, warned: $0.warned) }
        if plans[id] != shown { plans[id] = shown }
    }

    private func withdraw(_ id: UUID) {
        if let notice = warnings.removeValue(forKey: id) { Notices.shared.dismiss(notice) }
        unwarn(id)
    }

    private func postWarning(of machine: Machine, in library: Library) {
        let id = machine.id
        let said = String(localized: "“\(machine.name)” shuts down in a minute.")
        let cancel = Notice.Action(title: String(localized: "Cancel")) { [weak self] in self?.cancel(id) }
        warnings[id] = Notices.shared.post(Notice(text: said, symbol: "power", actions: [cancel]),
                                           lasting: .seconds(ShutdownPlan.warning))
        _ = library.notifyIfUnseen(machine.name, said, id: id.uuidString + ".shutdown")
    }
}
