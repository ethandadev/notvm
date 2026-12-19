import AppKit
import Foundation
import Observation
import UniformTypeIdentifiers

/// The machines whose screens are being filmed, and where to. Kept apart from the library, which the app's pages share.
@MainActor
@Observable
final class Recordings {
    static let shared = Recordings()

    struct Take: Equatable {
        let since: Date
        let file: URL
    }

    private(set) var active: [UUID: Take] = [:]

    func begin(_ id: UUID, file: URL, at date: Date = .now) { active[id] = Take(since: date, file: file) }
    func end(_ id: UUID) { active[id] = nil }
    /// A machine that is no longer running films no more: forget the takes of those not in `running`, so that its next
    /// run does not show a film that is not being made, or refuse to start one.
    func end(except running: Set<UUID>) { active = active.filter { running.contains($0.key) } }
}

extension Library {
    /// Note that a machine was started now, for the "last started" the page and the list can show.
    func markStarted(_ id: UUID, at date: Date = .now) {
        guard var machine = machines.first(where: { $0.id == id }) else { return }
        machine.lastStarted = date
        update(machine)
    }

    /// The words that put `request` to a machine's control socket for filming: `record 0 <file>` films until told to
    /// stop, and `record sound 0 <file>` adds the sound the machine makes. Nil for a file name that would break the line.
    nonisolated static func recordRequest(to file: String, sound: Bool) -> String? {
        guard file.hasPrefix("/"), !file.contains("\n"), !file.contains("\r") else { return nil }
        return "record \(sound ? "sound " : "")0 \(file)"
    }

    /// Ask where to save a film of the machine's screen, then start it. `sound` adds what the machine plays.
    func startRecording(of id: UUID, sound: Bool) {
        guard let machine = machines.first(where: { $0.id == id }), machine.hasControls, running.contains(id),
              Recordings.shared.active[id] == nil else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.mpeg4Movie]
        panel.nameFieldStringValue = "\(machine.name) \(Date.now.formatted(.iso8601.year().month().day())).mp4"
        panel.message = String(localized: "Choose where to save the film of the screen.")
        guard panel.runModal() == .OK, let url = panel.url else { return }
        guard let request = Self.recordRequest(to: url.path, sound: sound) else {
            problem = String(localized: "That file name cannot be used for a film.")
            return
        }
        Task {
            if await ask(request, of: id, within: 5000) { Recordings.shared.begin(id, file: url) }
        }
    }

    /// End the film, which the machine finishes writing before it answers.
    func stopRecording(of id: UUID) {
        guard let take = Recordings.shared.active[id] else { return }
        Task {
            // Whatever the answer, the film is over: a machine that has stopped no longer films.
            let finished = await ask("record stop", of: id, within: 60_000)
            Recordings.shared.end(id)
            if finished { NSWorkspace.shared.activateFileViewerSelecting([take.file]) }
        }
    }
}
