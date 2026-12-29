import AppKit
import Foundation
import Observation
import UniformTypeIdentifiers

/// The machines whose screens are being filmed, and where to. Kept apart from the library, which the app's pages share.
/// Also kept in the preferences, since a machine goes on filming after the app is quit and the film has to be stopped.
@MainActor
@Observable
final class Recordings {
    static let shared = Recordings()

    struct Take: Equatable, Codable {
        let since: Date
        let file: URL
        /// The process that is filming: a machine that has been stopped and started since films nothing.
        var pid: Int32?
        /// Which monitor is filmed, from 0. Nil for the first, as in what an earlier app kept.
        var monitor: Int?
        /// The number its window's title gives it.
        var display: Int { (monitor ?? 0) + 1 }
    }

    private(set) var active: [UUID: Take] = [:] {
        didSet { if active != oldValue { save() } }
    }
    @ObservationIgnored private let store: UserDefaults
    /// The machines asked to stop filming that have not answered yet.
    @ObservationIgnored fileprivate var stopping: Set<UUID> = []
    /// What an earlier run of the app left, until the machines have been asked whether they still run.
    @ObservationIgnored private var left: [UUID: Take]
    private static let key = "recordings"

    init(store: UserDefaults = .app) {
        self.store = store
        let kept = store.data(forKey: Self.key).flatMap { try? JSONDecoder().decode([String: Take].self, from: $0) } ?? [:]
        left = Dictionary(uniqueKeysWithValues: kept.compactMap { id, take in UUID(uuidString: id).map { ($0, take) } })
    }

    func begin(_ id: UUID, file: URL, pid: Int32? = nil, monitor: Int = 0, at date: Date = .now) {
        active[id] = Take(since: date, file: file, pid: pid, monitor: monitor == 0 ? nil : monitor)
    }

    func end(_ id: UUID) { active[id] = nil }

    /// A machine that is no longer running films no more: forget the takes of those not in `running`, so that its next
    /// run does not show a film that is not being made, or refuse to start one.
    func end(except running: Set<UUID>) {
        for (id, take) in active where !running.contains(id) { Self.recover(take) }
        active = active.filter { running.contains($0.key) }
    }

    /// A machine that was killed could not give its film the name asked for: it is beside it, under a longer one, and
    /// plays up to about a second before the end. Give it its name, unless its process lives or something has the name.
    nonisolated static func recover(_ take: Take) {
        guard let pid = take.pid, kill(pid, 0) != 0, errno == ESRCH else { return }
        // `moveItem` never replaces anything.
        try? FileManager.default.moveItem(atPath: "\(take.file.path).\(pid).part.mp4", toPath: take.file.path)
    }

    /// Take in what the running machines say of themselves. The first time, the films an earlier run of the app left are
    /// taken up again for the processes that began them, and dropped for every other.
    func match(_ statuses: [UUID: Control.Status]) {
        let first = !left.isEmpty
        let before = left.merging(active) { $1 }
        let found = left.filter { id, take in take.pid != nil && statuses[id]?.pid == take.pid }
        left = [:]
        // A process that did not begin the film is not making it, however soon it took the other's place.
        active = active.merging(found) { now, _ in now }.filter { id, take in
            guard let began = take.pid, let now = statuses[id]?.pid else { return true }
            return began == now
        }
        for (id, take) in before where active[id] == nil { Self.recover(take) }
        // Those not taken up are forgotten.
        if first { save() }
    }

    private func save() {
        // Not before the first look at the machines: what an earlier run left is still to be read back.
        let takes = left.merging(active) { $1 }
        let kept = Dictionary(uniqueKeysWithValues: takes.map { ($0.key.uuidString, $0.value) })
        if kept.isEmpty {
            store.removeObject(forKey: Self.key)
        } else {
            store.set(try? JSONEncoder().encode(kept), forKey: Self.key)
        }
    }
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
    nonisolated static func recordRequest(to file: String, sound: Bool, monitor: Int = 0) -> String? {
        guard file.hasPrefix("/"), Control.isOneLine(file) else { return nil }
        return "record \(monitor == 0 ? "" : "monitor=\(monitor) ")\(sound ? "sound " : "")0 \(file)"
    }

    /// A name for a film of a machine's screen.
    nonisolated static func filmName(of name: String, display: Int? = nil, at date: Date = .now) -> String {
        let which = display.map { " (display \($0))" } ?? ""
        return "\(name)\(which) \(date.formatted(.iso8601.year().month().day())).mp4"
    }

    /// Ask where to save a film of the machine's screen, then start it. `sound` adds what the machine plays. With
    /// `front`, the monitor whose window is in front is filmed, and otherwise the first. A machine films one at a time.
    func startRecording(of id: UUID, sound: Bool, front: Bool = false) {
        guard let machine = machines.first(where: { $0.id == id }), machine.hasControls, running.contains(id),
              Recordings.shared.active[id] == nil else { return }
        guard front, machine.monitorCount > 1 else { return askWhereToFilm(machine, sound: sound, monitor: 0) }
        Task {
            let monitor = await frontMonitor(of: machine)
            // Asked for twice before the first was answered, the one film is enough.
            guard Recordings.shared.active[id] == nil else { return }
            askWhereToFilm(machine, sound: sound, monitor: monitor)
        }
    }

    private func askWhereToFilm(_ machine: Machine, sound: Bool, monitor: Int) {
        let id = machine.id
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.mpeg4Movie]
        panel.nameFieldStringValue = Self.filmName(of: machine.name,
                                                   display: Self.displayNumber(of: monitor, on: machine))
        panel.message = String(localized: "Choose where to save the film of the screen.")
        guard panel.runModal() == .OK, let url = panel.url else { return }
        guard let request = Self.recordRequest(to: url.path, sound: sound, monitor: monitor) else {
            problem = String(localized: "That file name cannot be used for a film.")
            return
        }
        let disk = machine.disk
        Task {
            guard await ask(request, of: id, within: 5000) else { return }
            let pid = await Task.detached { Control.status(disk, within: 1000)?.pid }.value
            Recordings.shared.begin(id, file: url, pid: pid ?? statuses[id]?.pid, monitor: monitor)
        }
    }

    /// End the film, which the machine finishes writing before it answers.
    func stopRecording(of id: UUID) {
        Task { await endRecording(of: id, ask: control) }
    }

    /// Ask the machine to stop filming. One that answers anything but that it has finished is not filming either, so
    /// that the button does not stay; one that does not answer may still be filming, and keeps it.
    func endRecording(of id: UUID, in chosen: Recordings? = nil,
                      ask: (String, String, Int32) async -> String?) async {
        let recordings = chosen ?? .shared
        guard let take = recordings.active[id], let machine = machines.first(where: { $0.id == id }),
              // Finishing takes a while, and a second request would be told that there is nothing to stop.
              recordings.stopping.insert(id).inserted else { return }
        defer { recordings.stopping.remove(id) }
        switch await ask(machine.disk, "record stop", 60_000) {
        case "ok":
            recordings.end(id)
            NSWorkspace.shared.activateFileViewerSelecting([take.file])
        case nil:
            alert(String(localized: "“\(machine.name)” is not responding"),
                  String(localized: "Try again, or use Force Stop."))
        // As `end` in `record.rs` says it.
        case "nothing is being recorded":
            recordings.end(id)
            Notices.shared.post(String(localized: "The recording had already ended."), symbol: "record.circle")
        case let why?:
            recordings.end(id)
            alert(String(localized: "“\(machine.name)” could not do that"), Self.sentence(why))
        }
    }
}
