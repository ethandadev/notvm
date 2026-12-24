import Foundation

/// What is done to every running machine at once.
extension Library {
    /// Whether a machine can be saved as it is: not a Mac one, nor one whose changes are thrown away.
    nonisolated static func canSuspend(_ machine: Machine) -> Bool { machine.hasControls && machine.disposable != true }

    private var runningMachines: [Machine] { machines.filter { running.contains($0.id) } }

    var canSuspendAll: Bool { runningMachines.allSatisfy(Self.canSuspend) }

    /// Suspend the running machines one after another, as each takes the disk for as much as its memory holds. Those
    /// that cannot be are left running and named. Returns the names of those that should have been saved and were not.
    @discardableResult
    func suspendAll() async -> [String] {
        guard suspendingAllAt == nil else { return runningMachines.map(\.name) }
        let found = runningMachines
        let left = found.filter { !Self.canSuspend($0) }.map(\.name)
        var failed: [String] = []
        var why: String?
        for machine in found where Self.canSuspend(machine) {
            // One may have stopped while those before it were being saved.
            guard running.contains(machine.id) else { continue }
            suspendingAllAt = machine.name
            if !(await suspendAndWait(machine.id)) {
                failed.append(machine.name)
                why = problem ?? why
            }
        }
        suspendingAllAt = nil
        if !left.isEmpty {
            let names = left.formatted(.list(type: .and))
            Notices.shared.post(String(localized: "Left running, as they cannot be suspended: \(names)."),
                                symbol: "exclamationmark.triangle", lasting: Notices.withAction)
        }
        if !failed.isEmpty {
            let names = failed.formatted(.list(type: .and))
            let still = String(localized: "Still running: \(names).")
            alert(String(localized: "Not every machine was suspended"), [still, why].compactMap { $0 }.joined(separator: " "))
        }
        return failed
    }

    /// Ask every running machine to turn itself off.
    func shutDownAll() { runningMachines.forEach { shutDown($0.id) } }
}
