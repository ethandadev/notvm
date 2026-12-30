import AppKit

/// The Dock icon showing the screen of the machine that runs, in a frame on the app's icon. Off with
/// `defaults write dev.ethanda.notvm dockPictureOff -bool true`.
@MainActor
final class DockPicture {
    static let shared = DockPicture()
    /// The key of the opt-out. There is no setting for it.
    nonisolated static let offKey = "dockPictureOff"
    /// Seconds between two looks at the screen.
    nonisolated static let interval: TimeInterval = 4

    private var last = Date.distantPast
    private var shown: UUID?
    private var asking = false
    /// What the picture's file held, to tell a screen on which nothing moved.
    private var file: Data?
    private let view = DockPictureView(frame: NSRect(x: 0, y: 0, width: 128, height: 128))

    /// How far the downloads have come, drawn as a bar on the icon; nil takes the bar away.
    func download(_ fraction: Double?) {
        view.progress = fraction
        guard let tile = NSApp?.dockTile else { return }
        draw(on: tile)
    }

    /// The machine whose screen is shown: the only one that runs, or else the selected one if it runs.
    nonisolated static func choose(running: [UUID], selected: UUID?) -> UUID? {
        if running.count == 1 { return running.first }
        if let selected, running.contains(selected) { return selected }
        return nil
    }

    nonisolated static func due(last: Date, now: Date) -> Bool { now.timeIntervalSince(last) >= interval }

    nonisolated static func enabled(_ defaults: UserDefaults = .app) -> Bool { !defaults.bool(forKey: offKey) }

    /// Called once a tick. Looks at the screen at most every few seconds, away from the main thread.
    func refresh(library: Library, now: Date = .now) {
        guard !library.stillLife, let tile = NSApp?.dockTile else { return }
        // A download's bar stays whether or not a screen is shown.
        let machines = library.machines.filter { library.running.contains($0.id) }
        guard Self.enabled(), let id = Self.choose(running: machines.map(\.id), selected: library.selected?.id),
              let machine = machines.first(where: { $0.id == id }) else {
            if shown != nil || (view.progress == nil && tile.contentView != nil) { clear(tile) }
            return
        }
        guard !asking, Self.due(last: last, now: now) else { return }
        asking = true
        last = now
        let disk = machine.disk
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("notvm-dock-\(id.uuidString).png")
        let hidden = library.hidesScreen(machine)
        library.shotAsked(file, of: machine)
        Task {
            let taken = await Task.detached { () -> Data? in
                defer { if hidden { try? FileManager.default.removeItem(at: file) } }
                return Control.ask(disk, "screenshot 480 \(file.path)", within: 1500) == "ok"
                    ? try? Data(contentsOf: file) : nil
            }.value
            asking = false
            if taken == nil { library.shotUnanswered(file, of: machine) }
            guard let taken, Self.enabled(), take(taken, of: id) else { return }
            draw(on: tile)
        }
    }

    /// Keep a new picture. Says whether the icon has to be drawn again: not for a screen on which nothing moved.
    func take(_ taken: Data, of id: UUID) -> Bool {
        if shown == id, file == taken { return false }
        guard let picture = NSImage(data: taken) else { return false }
        (view.picture, shown, file) = (picture, id, taken)
        return true
    }

    private func clear(_ tile: NSDockTile) {
        shown = nil
        file = nil
        view.picture = nil
        draw(on: tile)
    }

    /// The icon as it is when there is nothing to add to it, and with what there is otherwise.
    private func draw(on tile: NSDockTile) {
        let wanted = view.picture == nil && view.progress == nil ? nil : view
        if tile.contentView !== wanted { tile.contentView = wanted }
        tile.display()
    }
}

/// The app's icon, with the picture in a rounded frame over its lower part. The badge is the system's, drawn above.
final class DockPictureView: NSView {
    var picture: NSImage?
    var progress: Double?

    override func draw(_ dirtyRect: NSRect) {
        NSApp?.applicationIconImage?.draw(in: bounds)
        defer { drawProgress() }
        guard let picture, picture.size.width > 0, picture.size.height > 0 else { return }
        let area = Self.frame(for: picture.size, in: bounds)
        NSGraphicsContext.saveGraphicsState()
        let shape = NSBezierPath(roundedRect: area, xRadius: 6, yRadius: 6)
        NSColor.black.withAlphaComponent(0.55).setFill()
        shape.fill()
        shape.addClip()
        picture.draw(in: area)
        NSGraphicsContext.restoreGraphicsState()
        NSColor.white.withAlphaComponent(0.85).setStroke()
        shape.lineWidth = 2
        shape.stroke()
    }

    /// A bar along the foot of the icon, under the picture.
    private func drawProgress() {
        guard let progress else { return }
        let track = Self.bar(in: bounds)
        let radius = track.height / 2
        NSColor.black.withAlphaComponent(0.65).setFill()
        NSBezierPath(roundedRect: track, xRadius: radius, yRadius: radius).fill()
        let inside = track.insetBy(dx: 2, dy: 2)
        NSColor.white.setFill()
        // Never narrower than it is high, so that it has both its round ends from the start.
        let width = max(inside.height, inside.width * min(1, max(0, progress)))
        NSBezierPath(roundedRect: NSRect(x: inside.minX, y: inside.minY, width: width, height: inside.height),
                     xRadius: inside.height / 2, yRadius: inside.height / 2).fill()
    }

    static func bar(in bounds: NSRect) -> NSRect {
        NSRect(x: bounds.minX + bounds.width * 0.12, y: bounds.minY + bounds.height * 0.04,
               width: bounds.width * 0.76, height: bounds.height * 0.09)
    }

    /// Where a picture of this size goes: as wide as the icon's body allows, kept in its proportions, low in the icon.
    static func frame(for size: NSSize, in bounds: NSRect) -> NSRect {
        let room = bounds.insetBy(dx: bounds.width * 0.12, dy: bounds.height * 0.12)
        let scale = min(room.width / size.width, room.height / size.height, 1000)
        let (width, height) = (size.width * scale, size.height * scale)
        return NSRect(x: bounds.midX - width / 2, y: bounds.minY + bounds.height * 0.14, width: width, height: height)
            .insetBy(dx: 0, dy: 0)
    }
}

extension Library {
    /// Keep the Dock icon's picture up to date; the library's tick calls this.
    func refreshDockPicture() { DockPicture.shared.refresh(library: self) }
}
