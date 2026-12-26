import Foundation

/// The small second drive an installer reads its answers from: a FAT12 file system of 8 MiB, made in memory, so that
/// nothing is mounted and no other program is run. It has room for the boot loader of an installer too.
enum AnswerDrive {
    private static let sector = 512
    private static let sectors = 16384
    private static let clusterSectors = 8
    private static let cluster = sector * clusterSectors
    private static let fatSectors = 6
    private static let rootEntries = 224
    private static let rootStart = 1 + 2 * fatSectors
    private static let dataStart = rootStart + rootEntries * 32 / sector
    private static let clusters = (sectors - dataStart) / clusterSectors

    /// The bytes of the image.
    static let size = sectors * sector

    /// A folder as it is being filled: its files, and the folders in it.
    private struct Folder {
        var files: [(name: String, content: Data)] = []
        var folders: [(name: String, folder: Folder)] = []

        mutating func add(_ path: ArraySlice<Substring>, _ content: Data) {
            if path.count == 1 {
                files.append((String(path.first!), content))
                return
            }
            let name = String(path.first!)
            let at = folders.firstIndex { $0.name == name } ?? folders.count
            if at == folders.count { folders.append((name, Folder())) }
            folders[at].folder.add(path.dropFirst(), content)
        }
    }

    /// The image holding `files`, each named by its path with `/` between its folders. Names are ASCII. All of them
    /// together must fit: a caller's mistake that does not is stopped here.
    static func image(label: String = "NOTVM", files: [(name: String, content: Data)]) -> Data {
        var image = [UInt8](repeating: 0, count: size)
        func put(_ bytes: some Collection<UInt8>, at offset: Int) {
            image.replaceSubrange(offset..<offset + bytes.count, with: bytes)
        }
        // Bytes a sector, sectors a cluster, reserved sectors, tables, root entries, sectors, medium, table's sectors.
        put([0xEB, 0x3C, 0x90] + Array("MSWIN4.1".utf8), at: 0)
        put(little(sector, 2) + [UInt8(clusterSectors)] + little(1, 2) + [2] + little(rootEntries, 2)
            + little(sectors, 2) + [0xF8] + little(fatSectors, 2) + little(32, 2) + little(64, 2), at: 11)
        put([0x80, 0, 0x29] + little(0x4E54_564D, 4) + padded(label, 11) + padded("FAT12", 8), at: 36)
        put([0x55, 0xAA], at: 510)

        var table = [Int](repeating: 0, count: clusters + 2)
        (table[0], table[1]) = (0xFF8, 0xFFF)
        var next = 2
        /// Room for `bytes` in a chain of clusters, and the first of them (0 for none).
        func take(_ bytes: Int) -> Int {
            let count = (bytes + cluster - 1) / cluster
            guard count > 0 else { return 0 }
            precondition(next + count <= clusters + 2, "the answer drive is too small")
            for at in next..<next + count { table[at] = at == next + count - 1 ? 0xFFF : at + 1 }
            defer { next += count }
            return next
        }
        func offset(of first: Int) -> Int { dataStart * sector + (first - 2) * cluster }

        /// The entries of a folder, after writing what is in it. `first` and `parent` are 0 for the root.
        func write(_ folder: Folder, first: Int, parent: Int) -> [UInt8] {
            var entries: [[UInt8]] = []
            var number = 0
            if first != 0 {
                entries = [entry(padded(".", 11), 0x10, first, 0), entry(padded("..", 11), 0x10, parent, 0)]
            }
            /// The entries of one name: the long ones, then a made-up short one that they stand in for.
            func name(_ text: String, _ attributes: UInt8, _ start: Int, _ length: Int) {
                number += 1
                let short = padded("FILE~\(number)", 8) + padded("", 3)
                entries += longName(text, short: short)
                entries.append(entry(short, attributes, start, length))
            }
            for child in folder.folders {
                // One cluster holds 128 entries, many more than these folders have.
                let start = take(cluster)
                put(write(child.folder, first: start, parent: first), at: offset(of: start))
                name(child.name, 0x10, start, 0)
            }
            for file in folder.files {
                let start = take(file.content.count)
                if start != 0 { put([UInt8](file.content), at: offset(of: start)) }
                name(file.name, 0x20, start, file.content.count)
            }
            return entries.flatMap { $0 }
        }
        var root = Folder()
        for file in files { root.add(file.name.split(separator: "/")[...], file.content) }
        put(entry(padded(label, 11), 0x08, 0, 0) + write(root, first: 0, parent: 0), at: rootStart * sector)

        var packed = [UInt8](repeating: 0, count: fatSectors * sector)
        for (number, value) in table.enumerated() {
            let at = number * 3 / 2
            if number % 2 == 0 {
                packed[at] = UInt8(value & 0xFF)
                packed[at + 1] |= UInt8(value >> 8)
            } else {
                packed[at] |= UInt8((value & 0xF) << 4)
                packed[at + 1] = UInt8(value >> 4)
            }
        }
        put(packed, at: sector)
        put(packed, at: (1 + fatSectors) * sector)
        return Data(image)
    }

    private static func little(_ value: Int, _ width: Int) -> [UInt8] {
        (0..<width).map { UInt8(truncatingIfNeeded: value >> (8 * $0)) }
    }

    private static func padded(_ text: String, _ length: Int) -> [UInt8] {
        Array(text.utf8.prefix(length)) + Array(repeating: 0x20, count: max(0, length - text.utf8.count))
    }

    private static func entry(_ name: [UInt8], _ attributes: UInt8, _ first: Int, _ length: Int) -> [UInt8] {
        name + [attributes] + Array(repeating: 0, count: 14) + little(first, 2) + little(length, 4)
    }

    /// The entries that give a file its name as it is written, last piece first, before its short one.
    private static func longName(_ name: String, short: [UInt8]) -> [[UInt8]] {
        let sum = short.reduce(UInt8(0)) { ($0 >> 1 | $0 << 7) &+ $1 }
        var units = Array(name.utf16)
        if units.count % 13 != 0 {
            units.append(0)
            units += Array(repeating: 0xFFFF, count: (13 - units.count % 13) % 13)
        }
        let pieces = units.count / 13
        return (0..<pieces).reversed().map { piece in
            var entry = [UInt8](repeating: 0, count: 32)
            entry[0] = UInt8(piece + 1) | (piece == pieces - 1 ? 0x40 : 0)
            (entry[11], entry[13]) = (0x0F, sum)
            for (index, unit) in units[piece * 13..<piece * 13 + 13].enumerated() {
                let at = index < 5 ? 1 + index * 2 : index < 11 ? 14 + (index - 5) * 2 : 28 + (index - 11) * 2
                (entry[at], entry[at + 1]) = (UInt8(unit & 0xFF), UInt8(unit >> 8))
            }
            return entry
        }
    }
}
