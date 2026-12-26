import Foundation

/// A `.hdd` folder of Parallels': `DiskDescriptor.xml`, and images that are either plain (raw) or expanding, whose
/// header and table are described in QEMU's `docs/interop/parallels.rst`. A snapshot is an image that holds what
/// changed since the one it sits on.
struct ParallelsDisk: Equatable, Sendable {
    /// One image file of a part of the disk, and where each of its clusters is in it.
    struct Layer: Equatable, Sendable {
        var file: URL
        /// The bytes of a cluster.
        var cluster: UInt64
        /// Where each cluster starts in the file, or 0 where the image does not hold it. Nil is a plain image,
        /// which holds them all.
        var table: [UInt64]?
    }

    /// The part of the disk from `start` for `length` bytes, its images from the oldest to the newest.
    struct Part: Equatable, Sendable {
        var start: UInt64
        var length: UInt64
        var layers: [Layer]
    }

    var parts: [Part]
    /// The size of the disk.
    var size: UInt64

    private static let topGUID = "{5fbaabe3-6958-40ff-92a7-860e329aab41}"
    private static let none = "{00000000-0000-0000-0000-000000000000}"
    private static let largest: UInt64 = 16 << 40

    static func read(_ folder: URL, of machine: String) throws -> ParallelsDisk {
        let bad = ForeignBundle.Refusal.unreadable("DiskDescriptor.xml")
        guard let url = ForeignBundle.inside(folder, "DiskDescriptor.xml"),
              let length = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, length <= 4 << 20,
              let data = try? Data(contentsOf: url),
              let document = try? XMLDocument(data: data, options: [.nodeLoadExternalEntitiesNever]),
              let root = document.rootElement(), root.name == "Parallels_disk_image" else { throw bad }
        func first(_ element: XMLElement?, _ name: String) -> XMLElement? { element?.elements(forName: name).first }
        func text(_ element: XMLElement?, _ name: String) -> String? {
            first(element, name)?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        let parameters = first(root, "Disk_Parameters")
        let engine = text(first(parameters, "Encryption"), "Engine")?.lowercased()
        if let engine, !engine.isEmpty, engine != none { throw ForeignBundle.Refusal.encrypted(machine) }

        let snapshots = first(root, "Snapshots")
        var parents: [String: String] = [:]
        for shot in snapshots?.elements(forName: "Shot") ?? [] {
            guard let id = text(shot, "GUID")?.lowercased() else { throw bad }
            parents[id] = text(shot, "ParentGUID")?.lowercased() ?? none
        }
        var top = text(snapshots, "TopGUID")?.lowercased()
        if top == nil {
            if parents[topGUID] != nil {
                top = topGUID
            } else {
                let leaves = parents.keys.filter { !parents.values.contains($0) }
                if leaves.count == 1 { top = leaves.first }
            }
        }

        var parts: [Part] = []
        for storage in first(root, "StorageData")?.elements(forName: "Storage") ?? [] {
            guard let start = text(storage, "Start").flatMap({ UInt64($0) }),
                  let end = text(storage, "End").flatMap({ UInt64($0) }),
                  start < end, end <= largest / 512 else { throw bad }
            var images: [String: (type: String, file: String)] = [:]
            for image in storage.elements(forName: "Image") {
                guard let id = text(image, "GUID")?.lowercased(), let type = text(image, "Type"),
                      let file = text(image, "File") else { throw bad }
                images[id] = (type, file)
            }
            // From the image in use down through the ones it sits on.
            var chain: [(type: String, file: String)] = []
            var next = top ?? (images.count == 1 ? images.keys.first : nil)
            var seen: Set<String> = []
            while let id = next, id != none {
                guard seen.insert(id).inserted, let image = images[id] else { throw bad }
                chain.append(image)
                next = parents[id]
            }
            guard !chain.isEmpty, chain.count <= 64 else { throw bad }
            let bytes = (end - start) * 512
            let layers = try chain.reversed().map { image in
                guard let file = ForeignBundle.inside(folder, image.file) else {
                    throw ForeignBundle.Refusal.unreadable(image.file)
                }
                return try layer(file, type: image.type, covering: bytes, of: machine)
            }
            parts.append(Part(start: start * 512, length: bytes, layers: layers))
        }
        parts.sort { $0.start < $1.start }
        // One after another, with no gap.
        var size: UInt64 = 0
        for part in parts {
            guard part.start == size else { throw bad }
            size += part.length
        }
        guard size > 0, size <= largest else { throw bad }
        return ParallelsDisk(parts: parts, size: size)
    }

    private static func layer(_ file: URL, type: String, covering bytes: UInt64, of machine: String) throws -> Layer {
        let bad = ForeignBundle.Refusal.unreadable(file.lastPathComponent)
        if type == "Plain" { return Layer(file: file, cluster: 1 << 20, table: nil) }
        guard type == "Compressed", let handle = try? FileHandle(forReadingFrom: file) else { throw bad }
        defer { try? handle.close() }
        guard let head = try? handle.read(upToCount: 64), head.count == 64 else { throw bad }
        let magic = String(decoding: head.prefix(16), as: UTF8.self)
        let extended = magic == "WithouFreSpacExt"
        guard extended || magic == "WithoutFreeSpace" else { throw bad }
        func word(_ at: Int) -> UInt64 {
            (0..<4).reduce(0) { $0 | UInt64(head[head.startIndex + at + $1]) << (8 * $1) }
        }
        let (version, tracks, entries) = (word(16), word(28), word(32))
        // Open for writing: the machine is running, or did not stop cleanly.
        if word(44) == 0x746F_6E59 { throw ForeignBundle.Refusal.running(machine) }
        guard version == 2, tracks > 0, tracks <= 1 << 17, entries <= 1 << 24 else { throw bad }
        let cluster = tracks * 512
        guard entries * cluster >= bytes else { throw bad }
        let length = (try? handle.seekToEnd()) ?? 0
        try? handle.seek(toOffset: 64)
        guard let raw = try? handle.read(upToCount: Int(entries) * 4), raw.count == Int(entries) * 4 else { throw bad }
        // Bit 0: the image is to be taken as empty.
        let empty = word(52) & 1 != 0
        var table = [UInt64](repeating: 0, count: Int(entries))
        if !empty {
            try raw.withUnsafeBytes { bytes in
                for index in 0..<Int(entries) {
                    let entry = UInt64(UInt32(littleEndian: bytes.loadUnaligned(fromByteOffset: index * 4, as: UInt32.self)))
                    guard entry != 0 else { continue }
                    let at = entry * (extended ? cluster : 512)
                    guard at < length else { throw bad }
                    table[index] = at
                }
            }
        }
        return Layer(file: file, cluster: cluster, table: table)
    }

    /// The disk opened to be read at any place.
    final class Reader {
        private let disk: ParallelsDisk
        private var files: [URL: FileHandle] = [:]

        init(_ disk: ParallelsDisk) { self.disk = disk }

        /// `count` bytes from `offset`, or nil where no image holds any of them, which reads as zeros.
        func read(at offset: UInt64, count: Int) throws -> Data? {
            var out = Data()
            var held = false
            var at = offset
            while out.count < count {
                let want = count - out.count
                guard let part = disk.parts.first(where: { at >= $0.start && at < $0.start + $0.length }) else {
                    out.append(Data(count: want))
                    break
                }
                let inPart = at - part.start
                var step = min(UInt64(want), part.length - inPart)
                var found: (Layer, UInt64)?
                for layer in part.layers.reversed() {
                    let within = inPart % layer.cluster
                    step = min(step, layer.cluster - within)
                    guard let table = layer.table else {
                        found = (layer, inPart)
                        break
                    }
                    let index = Int(inPart / layer.cluster)
                    if index < table.count, table[index] != 0 {
                        found = (layer, table[index] + within)
                        break
                    }
                }
                if let (layer, place) = found {
                    let handle = try files[layer.file] ?? FileHandle(forReadingFrom: layer.file)
                    files[layer.file] = handle
                    try handle.seek(toOffset: place)
                    var bytes = try handle.read(upToCount: Int(step)) ?? Data()
                    // A file may end inside its last cluster.
                    if bytes.count < Int(step) { bytes.append(Data(count: Int(step) - bytes.count)) }
                    out.append(bytes)
                    held = true
                } else {
                    out.append(Data(count: Int(step)))
                }
                at += step
            }
            return held ? out : nil
        }
    }

    /// Write the disk to `file` as a raw one, which must not be there yet. Where it holds zeros, the file stays empty.
    func write(to file: URL) throws {
        try Data().write(to: file, options: .withoutOverwriting)
        let out = try FileHandle(forWritingTo: file)
        defer { try? out.close() }
        try out.truncate(atOffset: size)
        let reader = Reader(self)
        let chunk = 1 << 20
        var at: UInt64 = 0
        while at < size {
            let count = Int(min(UInt64(chunk), size - at))
            try autoreleasepool {
                if let bytes = try reader.read(at: at, count: count), bytes.contains(where: { $0 != 0 }) {
                    try out.seek(toOffset: at)
                    try out.write(contentsOf: bytes)
                }
            }
            at += UInt64(count)
        }
        try out.synchronize()
    }

    /// The most that `write` can put on the Mac's disk.
    var held: UInt64 {
        parts.reduce(0) { total, part in
            var indexes: Set<Int> = []
            var cluster: UInt64 = 0
            for layer in part.layers {
                guard let table = layer.table else { return total + part.length }
                cluster = max(cluster, layer.cluster)
                for (index, at) in table.enumerated() where at != 0 { indexes.insert(index) }
            }
            return total + min(part.length, UInt64(indexes.count) * cluster)
        }
    }
}
