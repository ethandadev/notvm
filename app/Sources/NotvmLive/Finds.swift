import Foundation
import Vision

/// Something in the picture that can be clicked.
struct Find: Equatable {
    enum Kind: Equatable {
        case link(URL)
        case phone
        case email
        case address
    }

    let kind: Kind
    /// What is copied, and what is shown before it is clicked.
    let text: String
    /// In parts of the picture, counted from its top left.
    let box: CGRect

    /// What a click will do, shown while the pointer is on it. A link is named by its host before all else.
    var hint: String {
        switch kind {
        case .link(let url): "Open \(Self.shown(url))"
        case .phone, .email, .address: "Copy \(text)"
        }
    }

    /// `url` with its host always whole, and the rest shortened if it is long.
    static func shown(_ url: URL) -> String {
        let host = Finds.host(of: url) ?? ""
        let whole = url.absoluteString
        guard let end = whole.range(of: host, options: .caseInsensitive)?.upperBound else { return host }
        let rest = whole[end...]
        return (url.scheme?.lowercased() == "http" ? "http://" : "") + host
            + (rest.count > 48 ? rest.prefix(46) + "…" : rest == "/" ? "" : rest)
    }
}

private extension Substring {
    /// `range` of `text`, a copy of this, as counts of characters.
    func distance(to range: Range<String.Index>, of text: String) -> Range<Int> {
        text.distance(from: text.startIndex, to: range.lowerBound)..<text.distance(from: text.startIndex, to: range.upperBound)
    }
}

/// Links, phone numbers and addresses in a picture, and where its text is. Read with Vision, on this Mac alone.
struct Finds: Equatable {
    var finds: [Find] = []
    /// Where each line of text is, in parts of the picture from its top left, from the top down.
    var lines: [CGRect] = []

    /// `read` on a thread of its own. Vision holds the thread it is called on while it waits for more work to be done,
    /// which may need one of Swift's: those are as many as the Mac has cores, and a few readings would hold them all.
    nonisolated static func readAside(_ picture: CGImage) async -> Finds {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: read(picture)) }
        }
    }

    nonisolated static func read(_ picture: CGImage) -> Finds {
        let text = VNRecognizeTextRequest()
        text.recognitionLevel = .accurate
        text.automaticallyDetectsLanguage = true
        // Addresses and commands are not words to be corrected.
        text.usesLanguageCorrection = false
        let codes = VNDetectBarcodesRequest()
        codes.symbologies = [.qr]
        guard (try? VNImageRequestHandler(cgImage: picture).perform([text, codes])) != nil else { return Finds() }
        var found = Finds()
        for line in text.results ?? [] {
            found.lines.append(fromTop(line.boundingBox))
            guard let best = line.topCandidates(1).first else { continue }
            for (kind, range) in kinds(in: best.string) {
                guard var box = (try? best.boundingBox(for: range)?.boundingBox).map(fromTop) else { continue }
                var (kind, text) = (kind, best.string[range])
                if case .link = kind {
                    // The box is that of the whole word, also of what is before the link in it.
                    let start = best.string[..<range.lowerBound].lastIndex(where: \.isWhitespace)
                        .map(best.string.index(after:)) ?? best.string.startIndex
                    let before = best.string.distance(from: start, to: range.lowerBound)
                    let trimmed = Gaps.trim(best.string[start..<range.upperBound], linkAfter: before, box: box, of: picture)
                    text = text.prefix(trimmed.characters)
                    box = trimmed.box
                    guard case .link(let url)? = kinds(in: String(text)).first?.0 else { continue }
                    kind = .link(url)
                }
                found.finds.append(Find(kind: kind, text: String(text), box: box))
            }
        }
        for code in codes.results ?? [] {
            guard let url = code.payloadStringValue.flatMap(URL.init(string:)), host(of: url) != nil else { continue }
            found.finds.append(Find(kind: .link(url), text: url.absoluteString, box: fromTop(code.boundingBox)))
        }
        found.lines.sort { $0.minY < $1.minY }
        found.finds.sort { ($0.box.minY, $0.box.minX) < ($1.box.minY, $1.box.minX) }
        return found
    }

    /// Vision counts from the bottom left.
    private static func fromTop(_ box: CGRect) -> CGRect {
        CGRect(x: box.minX, y: 1 - box.maxY, width: box.width, height: box.height)
    }

    /// What `line` holds that can be clicked, and where in it.
    static func kinds(in line: String) -> [(Find.Kind, Range<String.Index>)] {
        // An address begins where it says so, also where the space before it was not seen.
        if let start = line.dropFirst().range(of: "https?://", options: .regularExpression)?.lowerBound {
            return [line[..<start], line[start...]].flatMap { part in
                kinds(in: String(part)).map { kind, range in
                    let from = part.distance(to: range, of: String(part))
                    return (kind, line.index(part.startIndex, offsetBy: from.lowerBound)
                        ..< line.index(part.startIndex, offsetBy: from.upperBound))
                }
            }
        }
        let types: NSTextCheckingResult.CheckingType = [.link, .phoneNumber, .address]
        guard let detector = try? NSDataDetector(types: types.rawValue) else { return [] }
        return detector.matches(in: line, range: NSRange(line.startIndex..., in: line)).compactMap { match in
            guard let range = Range(match.range, in: line) else { return nil }
            let text = String(line[range])
            switch match.resultType {
            case .phoneNumber: return isPhone(text) ? (.phone, range) : nil
            case .address: return (.address, range)
            case .link:
                guard var url = match.url else { return nil }
                // One that does not say how is tried the safe way, not as the detector makes it.
                if url.scheme == "http", !text.lowercased().hasPrefix("http:"),
                   let safe = URL(string: "https://" + text) { url = safe }
                if url.scheme?.lowercased() == "mailto" { return (.email, range) }
                return host(of: url) != nil && !isFile(text) ? (.link(url), range) : nil
            default: return nil
            }
        }
    }

    /// The host of a web page in plain letters. The machine's screen is not to be trusted: only http and https count,
    /// and only with a host that can be shown as it is, no name in another script that passes for a Latin one.
    static func host(of url: URL) -> String? {
        guard ["http", "https"].contains(url.scheme?.lowercased()), url.user == nil,
              let host = url.host(percentEncoded: false), !host.isEmpty,
              host.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || ".-:".contains($0)) }) else { return nil }
        return host
    }

    /// `install.sh` and `README.md` are files on nearly every screen, though a country has that ending.
    private static func isFile(_ text: String) -> Bool {
        let endings: Set = ["sh", "md", "py", "rs", "pl", "ps", "so", "cc", "zip", "mov", "app", "mk", "in", "la", "pub", "java"]
        return !text.contains("/") && !text.lowercased().hasPrefix("www.")
            && endings.contains(text.split(separator: ".").last?.lowercased() ?? "")
    }

    /// Four numbers with dots are a machine's address, and digits alone may be anything.
    private static func isPhone(_ text: String) -> Bool {
        let digits = text.filter(\.isNumber).count
        return digits >= 7 && text.filter({ $0 == "." }).count < 3
            && (text.contains { " ()-+.".contains($0) } || digits == 10)
    }
}
