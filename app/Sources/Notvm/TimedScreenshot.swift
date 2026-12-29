import SwiftUI

/// Pictures of a machine's screen taken a few seconds after they are asked for, so that there is time to open a menu in
/// the machine first. One waits for each machine at most.
@MainActor
final class TimedScreenshots {
    static let shared = TimedScreenshots()
    /// How long there is, which the notice and the menu say in words.
    nonisolated static let wait: Duration = .seconds(5)

    private var waiting: [UUID: (task: Task<Void, Never>, notice: UUID)] = [:]

    /// Copy the screen of the machine `id` once `wait` is over, and say that this is coming. Asked again meanwhile,
    /// it starts over. Tests say how long.
    func take(of id: UUID, in library: Library, on clipboard: NSPasteboard = .general,
              after wait: Duration = TimedScreenshots.wait) {
        guard let machine = library.machines.first(where: { $0.id == id }) else { return }
        cancel(id)
        let cancel = Notice.Action(title: String(localized: "Cancel")) { [weak self] in self?.cancel(id) }
        let notice = Notices.shared.post(String(localized: "Taking a picture of “\(machine.name)” in 5 seconds"),
                                         symbol: "timer", action: cancel, lasting: wait)
        let task = Task { [weak self, weak library] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            self?.waiting[id] = nil
            // VoiceOver has it stay longer than the wait.
            Notices.shared.dismiss(notice)
            // A machine that has stopped is let be, without a word. One only just gone is still listed as running, so
            // its process is looked for too.
            guard let library, library.running.contains(id), let pid = library.statuses[id]?.pid,
                  library.isMachine(pid) else { return }
            // Whichever is in front by now: the wait is time to go to a monitor and open a menu there.
            await library.putScreenshot(of: id, front: true, on: clipboard)
        }
        waiting[id] = (task, notice)
    }

    /// Take no picture of the machine after all.
    func cancel(_ id: UUID) {
        guard let (task, notice) = waiting.removeValue(forKey: id) else { return }
        task.cancel()
        Notices.shared.dismiss(notice)
    }
}

/// Copy Screenshot in 5 Seconds: the menu's item, by itself.
struct TimedScreenshotButton: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        Button("Copy Screenshot in 5 Seconds") {
            if let machine { TimedScreenshots.shared.take(of: machine.id, in: library) }
        }
        .help("Time to open a menu in the machine before the picture is taken")
        .disabled(!(machine.map {
            library.running.contains($0.id) && $0.hasControls && library.statuses[$0.id]?.paused != true
        } ?? false))
    }
}

extension PaletteCommand {
    /// The same in the command palette, for a running machine. Nothing for a paused one, where no menu can be opened.
    @MainActor static func timedScreenshot(of machine: Machine, in library: Library) -> [PaletteCommand] {
        let id = machine.id
        guard library.statuses[id]?.paused != true else { return [] }
        return [PaletteCommand(id: "timed-screenshot \(id)",
                               title: String(localized: "Copy Screenshot of \(machine.name) in 5 Seconds"),
                               symbol: "timer", tags: machine.tags ?? [], queryOnly: true) {
            TimedScreenshots.shared.take(of: id, in: library)
        }]
    }
}
