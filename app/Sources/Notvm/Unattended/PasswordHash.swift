import CryptoKit
import Foundation

/// The SHA-512 form of `crypt`, `$6$salt$hash`, which every Linux installer takes in place of a password. macOS's own
/// `crypt` has no such form. As Ulrich Drepper wrote it down, with the usual 5000 rounds.
enum PasswordHash {
    private static let alphabet = Array("./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz")

    /// Sixteen characters of the system's randomness.
    static func salt() -> String {
        var generator = SystemRandomNumberGenerator()
        return String((0..<16).map { _ in alphabet.randomElement(using: &generator)! })
    }

    static func sha512(_ password: String, salt: String = PasswordHash.salt()) -> String {
        let key = Array(password.utf8)
        let salt = Array(salt.utf8.prefix(16))
        let other = digest(key + salt + key)
        var first = key + salt + repeated(other, to: key.count)
        var count = key.count
        while count > 0 {
            first += count & 1 == 1 ? other : key
            count >>= 1
        }
        var result = digest(first)
        let p = repeated(digest(repeated(key, to: key.count * key.count)), to: key.count)
        let s = repeated(digest(repeated(salt, to: salt.count * (16 + Int(result[0])))), to: salt.count)
        for round in 0..<5000 {
            var next = round & 1 == 1 ? p : result
            if round % 3 != 0 { next += s }
            if round % 7 != 0 { next += p }
            next += round & 1 == 1 ? result : p
            result = digest(next)
        }
        var encoded = ""
        func encode(_ bits: Int, _ characters: Int) {
            var bits = bits
            for _ in 0..<characters {
                encoded.append(alphabet[bits & 63])
                bits >>= 6
            }
        }
        for i in 0..<21 {
            // The three bytes of each group change places from one group to the next.
            let three = [i, i + 21, i + 42]
            let turn = i % 3
            encode(Int(result[three[turn]]) << 16 | Int(result[three[(turn + 1) % 3]]) << 8
                | Int(result[three[(turn + 2) % 3]]), 4)
        }
        encode(Int(result[63]), 2)
        return "$6$\(String(decoding: salt, as: UTF8.self))$\(encoded)"
    }

    private static func digest(_ bytes: [UInt8]) -> [UInt8] { Array(SHA512.hash(data: bytes)) }

    /// `bytes` over and over, `length` of them.
    private static func repeated(_ bytes: [UInt8], to length: Int) -> [UInt8] {
        guard !bytes.isEmpty else { return [] }
        return (0..<length).map { bytes[$0 % bytes.count] }
    }
}
