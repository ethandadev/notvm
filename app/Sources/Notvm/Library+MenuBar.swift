import AppKit

/// What the menu bar offers that is more than one call.
extension Library {
    /// The newest snapshot of a machine that is off, by the time in its name or its file, after a question. It is
    /// listed first when the library has not read them yet.
    func restoreLastSnapshot(of machine: Machine) async {
        guard !running.contains(machine.id), !busy.contains(machine.id) else { return }
        if snapshots[machine.id] == nil { await loadSnapshots(machine) }
        let disk = machine.disk
        let listed = snapshots[machine.id] ?? []
        let dates = await Task.detached {
            listed.reduce(into: [String: Date]()) { $0[$1] = SnapshotOrder.date(disk: disk, name: $1) }
        }.value
        guard let name = SnapshotOrder.newestFirst(listed, dates: dates).first else {
            Notices.shared.post(String(localized: "“\(machine.name)” has no snapshots yet"), symbol: "camera.metering.none")
            return
        }
        let alert = NSAlert()
        alert.messageText = String(localized: "Go back to “\(SnapshotsView.title(of: name))”?")
        alert.informativeText = isSuspended(machine)
            ? String(localized: "What the disk holds now is kept as a snapshot of its own. The saved state is discarded.")
            : String(localized: "What the disk holds now is kept as a snapshot of its own.")
        alert.addButton(withTitle: String(localized: "Restore"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        NSApp.activate()
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        UserDefaults.standard.set(name, forKey: SnapshotOrder.restoredKey(machine.id))
        await snapshot("restore", name, of: machine)
    }
}
