import AppKit
import SwiftUI

/// Turning a running machine off by its power button and starting it again, with or without a snapshot while it is off.
/// The power is never cut for it: a system that does not shut down is left as it is.
struct Restart: Equatable {
    enum Step: Equatable {
        /// Asked to shut down, and waited for.
        case shuttingDown
        /// It is off, and what comes between that and the start is being done.
        case between
    }

    /// Whether a snapshot is taken while the machine is off.
    let snapshot: Bool
    /// When to give up on its shutting down. Time the Mac sleeps does not count: the system in the machine sleeps too.
    let deadline: SuspendingClock.Instant
    var step = Step.shuttingDown

    /// How long a system has to shut down.
    static let patience: TimeInterval = 90

    /// The question before it, as a menu or a page asks for it.
    struct Request: Equatable {
        let machine: UUID
        var snapshot = false
    }
}

extension Library {
    /// Whether a restart is a thing to offer for this machine: not one that loses everything when it powers off, by how
    /// it runs now or by how it is set now.
    func offersRestart(_ machine: Machine) -> Bool {
        running.contains(machine.id) && machine.disposable != true && launchRecord(of: machine.id)?.disposable != true
    }

    /// Whether it can be done at this moment. A paused system would not hear its power button.
    func canRestart(_ machine: Machine) -> Bool {
        offersRestart(machine) && restarts[machine.id] == nil && !suspending.contains(machine.id)
            && !busy.contains(machine.id) && statuses[machine.id]?.paused != true
    }

    /// Shut the machine down, and once it is off start it again, taking a snapshot in between if asked to. The person
    /// has answered the question by now.
    @discardableResult
    func restart(_ id: UUID, snapshot: Bool = false, now: SuspendingClock.Instant = .now) -> Task<Void, Never>? {
        guard let machine = machines.first(where: { $0.id == id }), canRestart(machine),
              !snapshot || machine.hasControls else { return nil }
        restarts[id] = Restart(snapshot: snapshot, deadline: now.advanced(by: .seconds(Restart.patience)))
        AccessibilityNotification.Announcement(snapshot ? String(localized: "Shutting down to take a snapshot…")
            : String(localized: "Shutting down to restart…")).post()
        return Task {
            // The last look at the screen, which is the picture the snapshot gets.
            if snapshot, !stillLife {
                let file = picture(of: id)
                shotAsked(file, of: machine)
                if await control(machine.disk, "screenshot 960 \(file.path)", 2000) != "ok" {
                    shotUnanswered(file, of: machine)
                }
                keepPicture((try? Data(contentsOf: file)).flatMap(NSImage.init(data:)), of: id)
                discardPicture(file, of: machine)
            }
            // It may have been called off meanwhile.
            if restarts[id] != nil { powerButton(self, id) }
        }
    }

    /// Nothing is started again that was waiting to be, as when the app is quit.
    func callOffRestarts() { restarts = [:] }

    /// Look at what each restart is waiting for. Called whenever it has been asked who is running.
    func advanceRestarts(now: SuspendingClock.Instant = .now) {
        for (id, restart) in restarts where restart.step == .shuttingDown {
            guard let machine = machines.first(where: { $0.id == id }) else {
                restarts[id] = nil
                continue
            }
            let gone = !running.contains(id) && !isStartedHere(id)
            if gone && isSuspended(machine) {
                // It was saved, not shut down: starting it now would be a resume, which nobody asked for.
                restarts[id] = nil
            } else if gone && !Self.inUse(machine.disk) {
                restarts[id]?.step = .between
                Task { await finishRestart(of: id) }
            } else if now >= restart.deadline {
                // Still answering, or silent with its disk still held, as one that has hung is.
                restarts[id] = nil
                alert(String(localized: "“\(machine.name)” did not shut down"), restart.snapshot
                    ? String(localized: "No snapshot was taken and it was not restarted. Look at its window, or use Force Stop.")
                    : String(localized: "It was not restarted. Look at its window, or use Force Stop."))
            }
        }
    }

    /// The machine is off: take the snapshot if one was asked for, and start it. A snapshot that fails is said, and
    /// does not keep the machine off.
    private func finishRestart(of id: UUID) async {
        defer { restarts[id] = nil }
        guard let restart = restarts[id], var machine = machines.first(where: { $0.id == id }) else { return }
        if restart.snapshot {
            await loadSnapshots(machine)
            let (before, problems) = (snapshots[id]?.count ?? 0, problemsRaised)
            await takeSnapshotAnnounced(of: machine)
            if (snapshots[id]?.count ?? 0) <= before, problemsRaised == problems {
                alert(String(localized: "No snapshot was taken of “\(machine.name)”"),
                      String(localized: "Its disk was in use."))
            }
        }
        // As it is now: it may have been changed, removed or started meanwhile.
        guard restarts[id] != nil, let now = machines.first(where: { $0.id == id }), !running.contains(id) else { return }
        machine = now
        guard launch(self, machine) else { return }
        Notices.shared.post(restart.snapshot ? String(localized: "Started “\(machine.name)” again")
            : String(localized: "Restarted “\(machine.name)”"), symbol: "arrow.clockwise")
    }
}
