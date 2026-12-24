import AppKit

/// Pictures of a running machine's screen, on the clipboard or in a file, and the notice that says so.
extension Library {
    /// Where the pictures a notice shows are kept until it goes, each in a folder of its own, so that it can be given a
    /// name a person would give it.
    var shots: URL { folder.appendingPathComponent("Shots") }

    /// A name for a picture of a machine's screen.
    nonisolated static func screenshotName(of name: String, at date: Date = .now) -> String {
        let safe = name.replacingOccurrences(of: "/", with: "-").replacingOccurrences(of: ":", with: "-")
        return "\(safe.hasPrefix(".") ? "Screen" : safe) \(date.formatted(.iso8601.year().month().day())).png"
    }

    /// Save the screen at full size where the user says.
    func saveScreenshot(of id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }) else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.png]
        panel.nameFieldStringValue = Self.screenshotName(of: machine.name)
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task { await saveScreenshot(of: id, to: url) }
    }

    /// Save the screen as `url`, and say so.
    func saveScreenshot(of id: UUID, to url: URL) async {
        // The machine writes it, to the library's folder, from where it is moved to where it was asked for.
        let temporary = folder.appendingPathComponent("\(id.uuidString).shot.png")
        guard await ask("screenshot 0 \(temporary.path)", of: id, within: 5000) else { return }
        do {
            // Replaced in one step, so that a failure leaves what was there.
            if FileManager.default.fileExists(atPath: url.path) {
                // The two have to be on the same volume for that.
                let near = try FileManager.default.url(
                    for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: url, create: true)
                defer { try? FileManager.default.removeItem(at: near) }
                let staged = near.appendingPathComponent(url.lastPathComponent)
                try FileManager.default.moveItem(at: temporary, to: staged)
                _ = try FileManager.default.replaceItemAt(url, withItemAt: staged)
            } else {
                try FileManager.default.moveItem(at: temporary, to: url)
            }
        } catch {
            problem = String(localized: "Could not save the picture: \(error.localizedDescription)")
            return
        }
        let show = Notice.Action(title: String(localized: "Show")) {
            NSWorkspace.shared.activateFileViewerSelecting([url])
        }
        Notices.shared.post(Notice(text: String(localized: "Saved screenshot"), symbol: "camera", actions: [show],
                                   picture: Self.thumbnail(of: url), file: url))
    }

    /// Put a picture of the screen, at full size, on the clipboard.
    func copyScreenshot(of id: UUID, to clipboard: NSPasteboard = .general) {
        Task { await putScreenshot(of: id, on: clipboard) }
    }

    func putScreenshot(of id: UUID, on clipboard: NSPasteboard) async {
        guard let machine = machines.first(where: { $0.id == id }) else { return }
        // One of its own for each asking: the shortcut held down asks again before the last one is read.
        let temporary = folder.appendingPathComponent("\(id.uuidString).\(UUID().uuidString).clip.png")
        guard await ask("screenshot 0 \(temporary.path)", of: id, within: 5000) else { return }
        defer { try? FileManager.default.removeItem(at: temporary) }
        guard let data = try? Data(contentsOf: temporary) else {
            problem = String(localized: "Could not copy the picture.")
            return
        }
        clipboard.clearContents()
        clipboard.setData(data, forType: .png)
        // Kept as a file as long as the notice is, to be dragged out or shared from it.
        let place = shots.appendingPathComponent(UUID().uuidString)
        var file: URL? = place.appendingPathComponent(Self.screenshotName(of: machine.name))
        do {
            try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true,
                                                    attributes: [.posixPermissions: 0o700])
            try data.write(to: file!)
        } catch {
            // The picture is on the clipboard all the same, which is what was asked for.
            file = nil
        }
        let notice = Notice(text: String(localized: "Screenshot copied"), symbol: "doc.on.doc",
                            picture: file.flatMap(Self.thumbnail), file: file)
        // Long enough to drag it out or share it.
        Notices.shared.post(notice, lasting: Notices.withAction) {
            // One handed to another app may still be being read; it goes when the app is next opened.
            if let file, ShareSheet.sent.contains(file) { return }
            try? FileManager.default.removeItem(at: place)
        }
    }

    /// A small copy of the picture in `file`, which does not need the file afterwards.
    nonisolated static func thumbnail(of file: URL) -> NSImage? {
        let options: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: 160]
        guard let source = CGImageSourceCreateWithURL(file as CFURL, nil),
              let small = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        return NSImage(cgImage: small, size: NSSize(width: small.width, height: small.height))
    }
}
