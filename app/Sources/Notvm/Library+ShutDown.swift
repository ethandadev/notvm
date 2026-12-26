import AppKit

/// A machine the person asked to shut down, which is waited for. A system may not hear its power button, or choose not
/// to act on it, and nothing else would say so.
struct ShutDownAsked {
    /// The run that was asked, so that a later one is not spoken of. 0 while it has not answered yet.
    let pid: Int32
    /// In time the Mac is awake: a guest stands still while it sleeps.
    let deadline: SuspendingClock.Instant
    /// The notice that says it is still running, once posted.
    var notice: UUID?
}

extension Library {
    /// Count from the first time it was asked, however often after; once it has been said, from the next.
    func noteShutDown(of id: UUID, now: SuspendingClock.Instant = .now) {
        guard running.contains(id), shutDownsAsked[id].map({ $0.notice != nil }) ?? true else { return }
        endShutDownWait(of: id)
        shutDownsAsked[id] = ShutDownAsked(pid: statuses[id]?.pid ?? 0, deadline: now.advanced(by: .seconds(Restart.patience)))
    }

    /// Say of each machine that has had its time and is still running that it did not shut down. Called whenever it has
    /// been asked who is running. Nothing is done to the machine: its power is cut only if the person says so.
    func advanceShutDowns(now: SuspendingClock.Instant = .now) {
        for (id, asked) in shutDownsAsked {
            let pid = statuses[id]?.pid ?? 0
            // Off, saved, restarting (which has its own words) or started again.
            guard let machine = machines.first(where: { $0.id == id }), running.contains(id), !wasSaved(id),
                  !suspending.contains(id), restarts[id] == nil, asked.pid == 0 || pid == 0 || pid == asked.pid else {
                endShutDownWait(of: id)
                continue
            }
            guard asked.notice == nil, now >= asked.deadline else { continue }
            let force = Notice.Action(title: String(localized: "Force Stop…")) { [weak self] in
                // The question before it is asked in the window of the app.
                self?.stopping = id
                self?.showMainWindow?()
                NSApp?.activate()
            }
            let text = String(localized: "“\(machine.name)” did not shut down")
            // It stays until it is answered, put away, or the machine is off.
            shutDownsAsked[id]?.notice = Notices.shared.post(
                Notice(text: text, symbol: "power", actions: [force]), lasting: .seconds(86_400))
            notifyIfUnseen(machine.name, String(localized: "Did not shut down. Look at its window, or use Force Stop."),
                           id: id.uuidString + ".shutdown")
        }
    }

    /// Wait for none of them: whoever asked says what became of them.
    func callOffShutDownWaits() { shutDownsAsked.keys.forEach(endShutDownWait) }

    private func endShutDownWait(of id: UUID) {
        if let notice = shutDownsAsked.removeValue(forKey: id)?.notice { Notices.shared.dismiss(notice) }
    }
}
