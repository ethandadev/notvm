import SwiftUI
import Vision

/// Reading a picture of a machine's screen, with Vision, on this Mac: nothing of it is sent anywhere or logged.
enum ScreenText {
    /// A line of text and where Vision saw it: in parts of the picture, counted from the bottom left.
    typealias Line = (text: String, box: CGRect)

    /// What a screen holds that is worth taking from it.
    struct Reading: Sendable, Equatable {
        /// The lines in the order they are read; empty when there is no text.
        var text = ""
        /// Where the first QR code that leads to a web page leads.
        var link: URL?
    }

    /// `lines` as one text: top to bottom, and left to right for those at about the same height, which Vision can
    /// give in any order.
    static func joined(_ lines: [Line]) -> String {
        var rows: [[Line]] = []
        for line in lines.sorted(by: { $0.box.midY > $1.box.midY }) {
            // Within half a line of the first of the row, so that a slope does not run all the rows into one.
            if let first = rows.last?.first,
               first.box.midY - line.box.midY < min(first.box.height, line.box.height) / 2 {
                rows[rows.count - 1].append(line)
            } else {
                rows.append([line])
            }
        }
        return rows.flatMap { $0.sorted { $0.box.minX < $1.box.minX } }.map(\.text).joined(separator: "\n")
    }

    static func words(in text: String) -> Int { text.split(whereSeparator: \.isWhitespace).count }

    /// The web page a code's words lead to, or nil for anything else. The machine's screen is not to be trusted, so
    /// only http and https count, and only with a host that can be shown as it is.
    static func link(from payload: String) -> URL? {
        guard let url = URL(string: payload), ["http", "https"].contains(url.scheme?.lowercased()),
              host(of: url) != nil else { return nil }
        return url
    }

    /// The host of `url` in plain letters, a name in another script in the form that cannot pass for a Latin one.
    static func host(of url: URL) -> String? {
        guard let host = url.host(percentEncoded: false), !host.isEmpty,
              host.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || ".-_:".contains($0)) }) else { return nil }
        return host
    }

    /// Read the picture in `data`. It takes a second or so, so not on the main thread.
    nonisolated static func read(_ data: Data) throws -> Reading {
        let text = VNRecognizeTextRequest()
        text.recognitionLevel = .accurate
        text.automaticallyDetectsLanguage = true
        text.usesLanguageCorrection = true
        let codes = VNDetectBarcodesRequest()
        codes.symbologies = [.qr]
        try VNImageRequestHandler(data: data).perform([text, codes])
        let lines = (text.results ?? []).compactMap { seen in
            seen.topCandidates(1).first.map { Line($0.string, seen.boundingBox) }
        }
        let found = (codes.results ?? []).compactMap { code in
            code.payloadStringValue.flatMap(link).map { Line($0.absoluteString, code.boundingBox) }
        }
        // The first of several in the order they would be read.
        let first = joined(found).split(separator: "\n").first
        return Reading(text: joined(lines), link: first.flatMap { URL(string: String($0)) })
    }

    /// What the notice says of `reading`.
    static func said(of reading: Reading) -> String {
        let count = words(in: reading.text)
        guard let host = reading.link.flatMap(host) else {
            if count == 0 { return String(localized: "No text found on the screen") }
            return count == 1 ? String(localized: "Copied 1 word from the screen")
                : String(localized: "Copied \(count) words from the screen")
        }
        if count == 0 { return String(localized: "A QR code on the screen leads to \(host).") }
        return count == 1 ? String(localized: "Copied 1 word from the screen. A QR code leads to \(host).")
            : String(localized: "Copied \(count) words from the screen. A QR code leads to \(host).")
    }
}

extension Library {
    /// Put the text on a machine's screen on the clipboard, and offer where a QR code on it leads. It is never gone to
    /// unasked. Tests say what `opening` does.
    func putScreenText(of id: UUID, front: Bool = false, on clipboard: NSPasteboard = .general,
                       opening: @escaping @MainActor (URL) -> Void = { NSWorkspace.shared.open($0) }) async {
        // Asked for again while it is being read, as by a shortcut held down, the one reading is enough.
        guard readingScreens.insert(id).inserted else { return }
        defer { readingScreens.remove(id) }
        // One of its own for each asking, and gone however this ends: it shows what was on the screen.
        let temporary = folder.appendingPathComponent("\(id.uuidString).\(UUID().uuidString).text.png")
        defer { try? FileManager.default.removeItem(at: temporary) }
        var monitor = 0
        if front, let machine = machines.first(where: { $0.id == id }) { monitor = await frontMonitor(of: machine) }
        guard await ask(Self.screenshotRequest(of: monitor, to: temporary.path), of: id, within: 5000) else {
            if let machine = machines.first(where: { $0.id == id }) { shotUnanswered(temporary, of: machine) }
            return
        }
        // Gone before the reading, which takes a while, in which the app may be quit.
        let picture = try? Data(contentsOf: temporary)
        try? FileManager.default.removeItem(at: temporary)
        // Vision holds its thread while it waits for more work to be done, which may need one of Swift's.
        let read = try? await offTheCooperativePool { try picture.map(ScreenText.read) }
        guard let read else {
            problem = String(localized: "Could not read the screen.")
            return
        }
        // With nothing read, what was on the clipboard stays.
        if !read.text.isEmpty {
            clipboard.clearContents()
            clipboard.setString(read.text, forType: .string)
        }
        var notice = Notice(text: ScreenText.said(of: read), symbol: "text.viewfinder")
        if let link = read.link {
            notice.actions = [
                Notice.Action(title: String(localized: "Open Link")) { opening(link) },
                Notice.Action(title: String(localized: "Copy Link")) {
                    clipboard.clearContents()
                    clipboard.setString(link.absoluteString, forType: .string)
                },
            ]
        }
        Notices.shared.post(notice, lasting: read.link == nil ? nil : Notices.withAction)
    }
}

/// Copy Text from the Screen: the menu's item, by itself.
struct CopyTextButton: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        Button("Copy Text from the Screen") { if let machine { Task { await library.putScreenText(of: machine.id, front: true) } } }
            .help("Read the text on the machine’s screen, on this Mac alone, and copy it")
            .disabled(!(machine.map { library.running.contains($0.id) && $0.hasControls } ?? false))
    }
}

extension PaletteCommand {
    /// The same in the command palette, for a running machine that has a screen to read.
    @MainActor static func screenText(of machine: Machine, in library: Library) -> [PaletteCommand] {
        let id = machine.id
        return [PaletteCommand(id: "copy-text \(id)",
                               title: String(localized: "Copy Text from the Screen of \(machine.name)"),
                               symbol: "text.viewfinder", tags: machine.tags ?? []) {
            Task { await library.putScreenText(of: id, front: true) }
        }]
    }
}
