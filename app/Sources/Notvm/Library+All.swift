import Foundation

/// How a round of Suspend All went: the names of those that were not saved, and the machines it took up and left running.
struct SuspendRound {
    var failed: [String] = []
    var unsaved: Set<UUID> = []
}

/// What is done to every running machine at once.
extension Library {
    /// Whether a machine can be saved as it is: not a Mac one, nor one whose changes are thrown away.
    nonisolated static func canSuspend(_ machine: Machine) -> Bool {
        machine.hasControls && machine.disposable != true && whyNeverSaved(machine) == nil
    }

    /// Why the machine's memory can never be written beside it, to suspend or to fork it: it holds what an encrypted
    /// second disk does, and is sealed only with the key of an encrypted first one.
    nonisolated static func whyNeverSaved(_ machine: Machine) -> String? {
        guard machine.system != .macos, machine.disposable != true, !DiskPassword.isNeeded(machine.disk),
              machine.secondDisk.map(DiskPassword.isNeeded) == true else { return nil }
        return String(localized:
            "This machine cannot be suspended or forked, as its second disk is encrypted and its first is not.")
    }

    private var runningMachines: [Machine] { machines.filter { running.contains($0.id) } }

    var canSuspendAll: Bool { runningMachines.allSatisfy(Self.canSuspend) }

    /// Suspend the running machines one after another, as each takes the disk for as much as its memory holds. Those
    /// that cannot be are left running and named. Returns the names of those that should have been saved and were not.
    @discardableResult
    func suspendAll() async -> [String] {
        // Quit's "Suspend and Quit" may come while one started from a menu is still going. Its answer counts, and what
        // was started since it began gets a round of its own.
        var earlier = SuspendRound()
        while let underWay = suspendingAll {
            let round = await underWay.value
            earlier.failed += round.failed
            earlier.unsaved.formUnion(round.unsaved)
        }
        let round = Task {
            // Cleared by the round itself, so that none who waited for it finds it still here.
            defer { suspendingAll = nil }
            return await suspendInTurn(except: earlier.unsaved)
        }
        suspendingAll = round
        return earlier.failed + (await round.value).failed
    }

    private func suspendInTurn(except done: Set<UUID>) async -> SuspendRound {
        let found = runningMachines.filter { !done.contains($0.id) && !wasSaved($0.id) }
        let kept = found.filter { !Self.canSuspend($0) }
        let left = kept.map(\.name)
        var unsaved = Set(kept.map(\.id))
        var failed: [String] = []
        var why: String?
        for machine in found where Self.canSuspend(machine) {
            // One may have stopped, or been saved, while those before it were being saved.
            guard running.contains(machine.id), !wasSaved(machine.id) else { continue }
            suspendingAllAt = machine.name
            if !(await suspendAndWait(machine.id)) {
                failed.append(machine.name)
                unsaved.insert(machine.id)
                why = problem ?? why
            }
        }
        suspendingAllAt = nil
        if !left.isEmpty {
            let names = left.formatted(.list(type: .and))
            let said = String(localized: "Left running, as they cannot be suspended: \(names).")
            // Asked for from the menu bar or the Dock, with no window to read it in.
            if !notifyIfUnseen(String(localized: "Suspend All"), said, id: NotificationRoute.suspendAllID) {
                Notices.shared.post(said, symbol: "exclamationmark.triangle", lasting: Notices.withAction)
            }
        }
        if !failed.isEmpty {
            let names = failed.formatted(.list(type: .and))
            let still = String(localized: "Still running: \(names).")
            alert(String(localized: "Not every machine was suspended"), [still, why].compactMap { $0 }.joined(separator: " "))
        }
        return SuspendRound(failed: failed, unsaved: unsaved)
    }

    /// Ask every running machine to turn itself off. One being saved is left alone: it ends without that.
    func shutDownAll() { runningMachines.filter { !suspending.contains($0.id) }.forEach { shutDown($0.id) } }
}
