import Foundation

/// What a disk says of the processor it is for, from the boot programs on its EFI system partition: each is a PE file,
/// whose header names one. GPT and FAT are read as the UEFI specification and Microsoft's FAT one describe them.
enum DiskProbe: Equatable {
    case arm(windows: Bool)
    case intel
    /// Starts the old PC way, through BIOS, which notvm has not.
    case bios
    case unknown(windows: Bool)

    static func read(_ disk: ParallelsDisk) throws -> DiskProbe {
        let reader = ParallelsDisk.Reader(disk)
        return try read { try reader.read(at: $0, count: $1) ?? Data(count: $1) }
    }

    private static let esp = Data([
        0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
    ])

    static func read(_ at: @escaping (UInt64, Int) throws -> Data) throws -> DiskProbe {
        let first = try at(0, 512)
        let header = try at(512, 92)
        guard header.starts(with: Data("EFI PART".utf8)) else {
            // A boot program in the first sector and no GPT.
            let signed = first.count == 512 && number(first, 510, 2) == 0xaa55
            return signed && first.prefix(440).contains(where: { $0 != 0 }) ? .bios : .unknown(windows: false)
        }
        let table = number(header, 72, 8)
        let entries = min(number(header, 80, 4), 128)
        let each = number(header, 84, 4)
        guard table < 1 << 32, each >= 128, each <= 4096 else { return .unknown(windows: false) }
        for index in 0..<entries {
            let entry = try at(table * 512 + index * each, 128)
            guard entry.prefix(16) == esp else { continue }
            let start = number(entry, 32, 8)
            guard start < 1 << 40 else { break }
            return try Fat(start: start * 512, at: at)?.verdict() ?? .unknown(windows: false)
        }
        return .unknown(windows: false)
    }

    /// The little-endian number of `bytes` bytes at `offset`.
    fileprivate static func number(_ data: Data, _ offset: Int, _ bytes: Int) -> UInt64 {
        guard data.count >= offset + bytes else { return 0 }
        return (0..<bytes).reduce(0) { $0 | UInt64(data[data.startIndex + offset + $1]) << (8 * $1) }
    }
}

/// A FAT16 or FAT32 file system, read as far as finding the `.efi` files.
private struct Fat {
    let at: (UInt64, Int) throws -> Data
    let cluster: Int
    let wide: Bool
    let tableAt: UInt64
    let dataAt: UInt64
    /// The root folder of FAT16 is a place of its own; of FAT32, a chain of clusters.
    let rootAt: UInt64
    let rootBytes: Int
    let rootCluster: UInt64

    struct Entry {
        var name: String
        var folder: Bool
        var cluster: UInt64
        var size: UInt64
    }

    init?(start: UInt64, at: @escaping (UInt64, Int) throws -> Data) throws {
        let boot = try at(start, 512)
        let n = { DiskProbe.number(boot, $0, $1) }
        let sector = n(11, 2), per = n(13, 1), reserved = n(14, 2), tables = n(16, 1), roots = n(17, 2)
        let tableSectors = n(22, 2) != 0 ? n(22, 2) : n(36, 4)
        guard [512, 1024, 2048, 4096].contains(sector), per > 0, per <= 128, reserved > 0, tables > 0, tables <= 4,
              tableSectors > 0 else { return nil }
        self.at = at
        cluster = Int(sector * per)
        guard cluster <= 1 << 16 else { return nil }
        wide = n(22, 2) == 0
        tableAt = start + reserved * sector
        rootAt = tableAt + tables * tableSectors * sector
        rootBytes = Int((roots * 32 + sector - 1) / sector * sector)
        dataAt = rootAt + UInt64(rootBytes)
        rootCluster = wide ? n(44, 4) : 0
    }

    private func chain(_ first: UInt64, limit: Int) throws -> Data {
        var out = Data()
        var now = first
        let end: UInt64 = wide ? 0x0fff_fff8 : 0xfff8
        while now >= 2, now < end, out.count < limit {
            out.append(try at(dataAt + (now - 2) * UInt64(cluster), cluster))
            let width = wide ? 4 : 2
            now = DiskProbe.number(try at(tableAt + now * UInt64(width), width), 0, width)
            if wide { now &= 0x0fff_ffff }
        }
        return out
    }

    private func entries(_ data: Data) -> [Entry] {
        let bytes = [UInt8](data)
        var found: [Entry] = []
        var long: [UInt16] = []
        for start in stride(from: 0, to: bytes.count - 31, by: 32) {
            let e = Array(bytes[start..<start + 32])
            if e[0] == 0 { break }
            if e[0] == 0xe5 {
                long = []
                continue
            }
            if e[11] == 0x0f {
                // A part of a long name, the last part first.
                let units = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].map { UInt16(e[$0]) | UInt16(e[$0 + 1]) << 8 }
                if e[0] & 0x40 != 0 { long = [] }
                long = units.prefix { $0 != 0 && $0 != 0xffff } + long
                continue
            }
            var name = String(decoding: long, as: UTF16.self)
            if name.isEmpty {
                let base = String(decoding: e[0..<8], as: UTF8.self).trimmingCharacters(in: .whitespaces)
                let ending = String(decoding: e[8..<11], as: UTF8.self).trimmingCharacters(in: .whitespaces)
                name = ending.isEmpty ? base : base + "." + ending
            }
            long = []
            if e[11] & 0x08 != 0 || name == "." || name == ".." { continue }
            let data = Data(e)
            found.append(Entry(
                name: name.lowercased(), folder: e[11] & 0x10 != 0,
                cluster: DiskProbe.number(data, 20, 2) << 16 | DiskProbe.number(data, 26, 2),
                size: DiskProbe.number(data, 28, 4)))
        }
        return found
    }

    /// The processor a PE file is for.
    private func machine(_ file: Entry) throws -> UInt64 {
        let head = try chain(file.cluster, limit: 4096)
        let pe = Int(DiskProbe.number(head, 0x3c, 4))
        guard head.starts(with: Data("MZ".utf8)), pe + 6 <= head.count,
              DiskProbe.number(head, pe, 4) == 0x4550 else { return 0 }
        return DiskProbe.number(head, pe + 4, 2)
    }

    func verdict() throws -> DiskProbe {
        let limit = 1 << 20
        let root = wide ? try chain(rootCluster, limit: limit) : try at(rootAt, min(rootBytes, limit))
        guard let efi = entries(root).first(where: { $0.folder && $0.name == "efi" }) else {
            return .unknown(windows: false)
        }
        var found: Set<UInt64> = []
        var windows = false
        var looked = 0
        var folders = [(efi, 0)]
        // Folders may point to themselves or to each other: each is read once, and counts like a program.
        var seen: Set<UInt64> = [efi.cluster]
        while let (folder, depth) = folders.popLast(), looked < 200 {
            looked += 1
            for entry in entries(try chain(folder.cluster, limit: 1 << 16)) {
                if entry.folder {
                    if depth == 0, entry.name == "microsoft" { windows = true }
                    if depth < 2, seen.insert(entry.cluster).inserted { folders.append((entry, depth + 1)) }
                } else if entry.name.hasSuffix(".efi"), looked < 200 {
                    looked += 1
                    found.insert(try machine(entry))
                }
            }
        }
        // ARM64 first: Windows for ARM keeps a program or two for other processors beside its own.
        if found.contains(0xaa64) { return .arm(windows: windows) }
        if found.contains(0x8664) || found.contains(0x14c) { return .intel }
        return .unknown(windows: windows)
    }
}
