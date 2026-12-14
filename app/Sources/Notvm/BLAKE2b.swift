import Foundation

/// BLAKE2b with a 64-byte digest and no key, as RFC 7693 describes it and `b2sum` computes it. CryptoKit does not have
/// it, and one installer's checksums are published in nothing else.
struct BLAKE2b {
    private static let iv: SIMD8<UInt64> = [
        0x6a09_e667_f3bc_c908, 0xbb67_ae85_84ca_a73b, 0x3c6e_f372_fe94_f82b, 0xa54f_f53a_5f1d_36f1,
        0x510e_527f_ade6_82d1, 0x9b05_688c_2b3e_6c1f, 0x1f83_d9ab_fb41_bd6b, 0x5be0_cd19_137e_2179,
    ]

    /// The order in which each round takes the sixteen words of a block. The last two of the twelve rounds take them
    /// as the first two do.
    private static let sigma: [UInt8] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
        14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3,
        11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4,
        7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8,
        9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13,
        2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9,
        12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11,
        13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10,
        6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5,
        10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0,
    ]

    private var state: SIMD8<UInt64>
    /// What has come and not been compressed: the last block is compressed differently, so even a full one waits until
    /// more is known to follow it.
    private var held = [UInt8](repeating: 0, count: 128)
    private var filled = 0
    /// Bytes compressed. No file has more than this counts.
    private var count: UInt64 = 0

    init() {
        state = Self.iv
        // The parameters: a digest of 64 bytes, no key, and one block after another rather than a tree.
        state[0] ^= 0x0101_0040
    }

    mutating func update(data: Data) {
        data.withUnsafeBytes { (input: UnsafeRawBufferPointer) in
            guard let start = input.baseAddress, !input.isEmpty else { return }
            var offset = 0
            if filled > 0 {
                offset = min(128 - filled, input.count)
                held.withUnsafeMutableBytes { $0.baseAddress!.advanced(by: filled).copyMemory(from: start, byteCount: offset) }
                filled += offset
                guard offset < input.count else { return }
                count += 128
                held.withUnsafeBytes { Self.compress(&state, $0.baseAddress!, count: count, last: false) }
                filled = 0
            }
            // Whole blocks straight from where they are.
            while input.count - offset > 128 {
                count += 128
                Self.compress(&state, start + offset, count: count, last: false)
                offset += 128
            }
            filled = input.count - offset
            held.withUnsafeMutableBytes { $0.baseAddress!.copyMemory(from: start + offset, byteCount: filled) }
        }
    }

    /// The digest of everything given so far.
    func finalize() -> [UInt8] {
        var state = state
        var block = held
        for index in filled..<128 { block[index] = 0 }
        block.withUnsafeBytes { Self.compress(&state, $0.baseAddress!, count: count + UInt64(filled), last: true) }
        return (0..<64).map { UInt8(truncatingIfNeeded: state[$0 / 8] >> ($0 % 8 * 8)) }
    }

    private static func compress(_ state: inout SIMD8<UInt64>, _ block: UnsafeRawPointer, count: UInt64, last: Bool) {
        var v0 = state[0], v1 = state[1], v2 = state[2], v3 = state[3]
        var v4 = state[4], v5 = state[5], v6 = state[6], v7 = state[7]
        var v8 = iv[0], v9 = iv[1], v10 = iv[2], v11 = iv[3]
        var v12 = iv[4] ^ count, v13 = iv[5], v14 = last ? ~iv[6] : iv[6], v15 = iv[7]
        sigma.withUnsafeBufferPointer { order in
            for round in 0..<12 {
                let row = round % 10 * 16
                @inline(__always) func word(_ index: Int) -> UInt64 {
                    let at = Int(order[row + index]) * 8
                    return UInt64(littleEndian: block.loadUnaligned(fromByteOffset: at, as: UInt64.self))
                }
                mix(&v0, &v4, &v8, &v12, word(0), word(1))
                mix(&v1, &v5, &v9, &v13, word(2), word(3))
                mix(&v2, &v6, &v10, &v14, word(4), word(5))
                mix(&v3, &v7, &v11, &v15, word(6), word(7))
                mix(&v0, &v5, &v10, &v15, word(8), word(9))
                mix(&v1, &v6, &v11, &v12, word(10), word(11))
                mix(&v2, &v7, &v8, &v13, word(12), word(13))
                mix(&v3, &v4, &v9, &v14, word(14), word(15))
            }
        }
        state ^= SIMD8(v0, v1, v2, v3, v4, v5, v6, v7)
        state ^= SIMD8(v8, v9, v10, v11, v12, v13, v14, v15)
    }

    @inline(__always)
    private static func mix(
        _ a: inout UInt64, _ b: inout UInt64, _ c: inout UInt64, _ d: inout UInt64, _ x: UInt64, _ y: UInt64
    ) {
        @inline(__always) func rotate(_ value: UInt64, _ bits: UInt64) -> UInt64 {
            value &>> bits | value &<< (64 - bits)
        }
        a = a &+ b &+ x
        d = rotate(d ^ a, 32)
        c = c &+ d
        b = rotate(b ^ c, 24)
        a = a &+ b &+ y
        d = rotate(d ^ a, 16)
        c = c &+ d
        b = rotate(b ^ c, 63)
    }
}
