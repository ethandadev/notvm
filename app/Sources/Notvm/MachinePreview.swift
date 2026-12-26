import Foundation

/// What the front of an exported machine says of it. An export is a tar file that may be many gigabytes; its first
/// members are a small picture of the machine's screen, if there is one, and its settings, so both are read without
/// going through the disks. The Quick Look extension is built of this file too, so it uses Foundation alone.
struct MachinePreview: Equatable {
    static let pictureName = "notvm-preview.png"
    static let settingsName = "notvm-machine.json"
    /// The most that is read of either: the file is from anywhere.
    static let largestPicture = 8 << 20
    static let largestSettings = 1 << 20

    var name: String
    var system: String
    var processors: Int?
    var memoryGB: Int?
    /// A PNG.
    var picture: Data?

    /// Read from the front of `file`; nil if it does not begin as an export does. Exports made before there was a
    /// picture begin with the settings, and are read the same.
    static func read(_ file: URL) -> MachinePreview? {
        guard let archive = try? FileHandle(forReadingFrom: file) else { return nil }
        defer { try? archive.close() }
        var picture: Data?
        var renamed: String?
        // A picture and the settings, each with what tar may put before it about its file.
        for _ in 0..<12 {
            guard let header = try? archive.read(upToCount: 512), header.count == 512 else { return nil }
            let bytes = [UInt8](header)
            guard let size = number(bytes[124..<136]), let at = try? archive.offset() else { return nil }
            var name = renamed ?? text(bytes[0..<100])
            renamed = nil
            if name.hasPrefix("./") { name.removeFirst(2) }
            let type = bytes[156]
            func body(atMost: Int) -> Data? {
                guard size <= atMost, let data = try? archive.read(upToCount: size), data.count == size else { return nil }
                return data
            }
            if type == UInt8(ascii: "x") {
                // pax: attributes of the member after it, among them a name the header has no room for.
                guard let records = body(atMost: largestSettings) else { return nil }
                renamed = path(in: records)
            } else if type == UInt8(ascii: "g") || name.hasPrefix("._") {
                // What the Mac keeps of a file beside it.
            } else if name == pictureName, picture == nil {
                guard let data = body(atMost: largestPicture) else { return nil }
                picture = data
            } else if name == settingsName {
                guard let data = body(atMost: largestSettings),
                      let settings = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let machine = settings["name"] as? String, let system = settings["system"] as? String
                else { return nil }
                return MachinePreview(name: machine, system: system, processors: settings["cpus"] as? Int,
                                      memoryGB: settings["memoryGB"] as? Int, picture: picture)
            } else {
                return nil
            }
            // On to the next header, past the rest of the last block.
            guard size <= Int.max - 511,
                  (try? archive.seek(toOffset: at + UInt64((size + 511) / 512 * 512))) != nil else { return nil }
        }
        return nil
    }

    /// How large a page to ask Quick Look for: without a picture there are only the two lines.
    var size: CGSize { CGSize(width: 560, height: picture == nil ? 120 : 460) }

    /// The page Quick Look shows. The picture is the attachment `screen`.
    var html: String {
        func escaped(_ text: String) -> String {
            text.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "<", with: "&lt;")
                .replacingOccurrences(of: ">", with: "&gt;").replacingOccurrences(of: "\"", with: "&quot;")
        }
        let facts = [system, processors.map { $0 == 1 ? "1 processor" : "\($0) processors" }, memoryGB.map { "\($0) GB of memory" }]
            .compactMap { $0 }.joined(separator: " · ")
        let screen = picture == nil ? "" : "<img src=\"cid:screen\" alt=\"\">"
        return """
            <!DOCTYPE html><html><head><meta charset="utf-8"><style>
            :root { color-scheme: light dark }
            body { font: 15px -apple-system; margin: 24px; text-align: center; overflow-wrap: anywhere }
            img { max-width: 100%; border-radius: 8px } h1 { font-size: 22px; margin-bottom: 4px }
            p { opacity: .65; margin-top: 0 }
            </style></head><body>\(screen)<h1>\(escaped(name))</h1><p>\(escaped(facts))</p></body></html>
            """
    }

    /// A number of a tar header: octal digits, or for what they cannot hold, binary with the top bit set.
    private static func number(_ field: ArraySlice<UInt8>) -> Int? {
        if let first = field.first, first & 0x80 != 0 {
            var value = Int(first & 0x7f)
            for byte in field.dropFirst() {
                guard value <= Int.max >> 8 else { return nil }
                value = value << 8 | Int(byte)
            }
            return value
        }
        return Int(text(field).trimmingCharacters(in: .whitespaces), radix: 8).flatMap { $0 >= 0 ? $0 : nil }
    }

    private static func text(_ field: ArraySlice<UInt8>) -> String {
        String(decoding: field.prefix { $0 != 0 }, as: UTF8.self)
    }

    /// The `path` of pax records, each `length key=value` and a line end.
    private static func path(in records: Data) -> String? {
        for line in records.split(separator: 0x0a) {
            let record = String(decoding: line, as: UTF8.self)
            guard let space = record.firstIndex(of: " ") else { continue }
            let pair = record[record.index(after: space)...]
            if pair.hasPrefix("path=") { return String(pair.dropFirst("path=".count)) }
        }
        return nil
    }
}
