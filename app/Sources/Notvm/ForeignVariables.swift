import Foundation

/// The boot entries of another program's UEFI, put into variables that notvm's firmware reads. QEMU's ARM firmware
/// and notvm's both keep them in an EDK2 variable store, but in flashes of their own shape, so the variables are
/// carried one by one into a new store (see `crates/notvm-core/src/setup/uefivars.rs`).
///
/// Only what stays true on other hardware goes over: the boot entries and their order, and what shim keeps for Linux.
/// Secure Boot's keys do not: notvm puts its own in.
enum ForeignVariables {
    /// The start of the flash as notvm's firmware writes it: the volume's header, then the store's.
    static let header: [UInt8] = [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0x8d, 0x2b, 0xf1, 0xff, 0x96, 0x76, 0x8b, 0x4c, 0xa9, 0x85, 0x27, 0x47, 0x07, 0x5b, 0x4f, 0x50,
        0, 0, 0x0c, 0, 0, 0, 0, 0, 0x5f, 0x46, 0x56, 0x48, 0x36, 0x0e, 0, 0, 0x48, 0, 0xeb, 0xf9, 0, 0, 0, 0x02,
        0x10, 0, 0, 0, 0, 0, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0x78, 0x2c, 0xf3, 0xaa, 0x7b, 0x94, 0x9a, 0x43, 0xa1, 0x80, 0x2e, 0x14, 0x4e, 0xc3, 0x77, 0x92,
        0xb8, 0xff, 0x03, 0, 0x5a, 0xfe, 0, 0, 0, 0, 0, 0,
    ]
    private static let authenticated = Array(header[0x48..<0x58])
    private static let global: [UInt8] = [
        0x61, 0xdf, 0xe4, 0x8b, 0xca, 0x93, 0xd2, 0x11, 0xaa, 0x0d, 0x00, 0xe0, 0x98, 0x03, 0x2b, 0x8c,
    ]
    private static let shim: [UInt8] = [
        0x50, 0xab, 0x5d, 0x60, 0x46, 0xe0, 0x00, 0x43, 0xab, 0xb6, 0x3d, 0xd8, 0x10, 0xdd, 0x8b, 0x23,
    ]
    private static let flash = 1 << 20
    private static let storeEnd = 0x40000

    /// A flash for notvm with what goes over from `source`, or nil if nothing does or it cannot be read.
    static func carried(from source: Data) -> Data? {
        let bytes = [UInt8](source.prefix(flash))
        guard bytes.count > 0x80, Array(bytes[0x28..<0x2c]) == Array("_FVH".utf8) else { return nil }
        func number(_ at: Int, _ width: Int) -> Int {
            (0..<width).reduce(0) { $0 | Int(bytes[at + $1]) << (8 * $1) }
        }
        let store = number(0x30, 2)
        guard store + 28 <= bytes.count, Array(bytes[store..<store + 16]) == authenticated else { return nil }
        let end = min(store + number(store + 16, 4), bytes.count)
        var at = store + 28
        // The newest of each variable that still counts, in the order first seen.
        var kept: [String: [UInt8]] = [:]
        var order: [String] = []
        while at + 60 <= end, number(at, 2) == 0x55aa {
            let state = bytes[at + 2]
            let (nameSize, dataSize) = (number(at + 36, 4), number(at + 40, 4))
            guard nameSize % 2 == 0, nameSize <= end, dataSize <= end, at + 60 + nameSize + dataSize <= end else {
                break
            }
            let total = 60 + nameSize + dataSize
            let guid = Array(bytes[at + 44..<at + 60])
            let units = stride(from: at + 60, to: at + 60 + nameSize, by: 2).map { UInt16(number($0, 2)) }
            let name = String(decoding: units.prefix { $0 != 0 }, as: UTF16.self)
            let nonVolatile = number(at + 4, 4) & 1 != 0
            let boot = guid == global && (name == "BootOrder" || name.wholeMatch(of: #/Boot[0-9A-F]{4}/#) != nil)
            // 0x3f is added; 0x3e is on the way to being replaced, and counts only if nothing has replaced it.
            if (state == 0x3f || state == 0x3e), nonVolatile, boot || (guid == shim && name.hasPrefix("Mok")) {
                let key = name + guid.description
                if kept[key] == nil { order.append(key) }
                if state == 0x3f || kept[key] == nil {
                    var record = Array(bytes[at..<at + total])
                    record[2] = 0x3f
                    kept[key] = record
                }
            }
            at += (total + 3) & ~3
        }
        guard !order.isEmpty else { return nil }
        var out = header
        for key in order {
            while out.count % 4 != 0 { out.append(0xff) }
            out += kept[key] ?? []
        }
        guard out.count <= storeEnd else { return nil }
        out += [UInt8](repeating: 0xff, count: flash - out.count)
        return Data(out)
    }
}
