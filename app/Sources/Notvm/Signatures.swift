import CryptoKit
import Foundation
import Security

/// The signatures distributions put over their lists of checksums. A list is only as good as the server it came from;
/// a signature made with a key that is written here holds whichever server answered.
///
/// Only what these distributions use is read: version 4 RSA signatures of OpenPGP with SHA-256 or SHA-512, and signify's
/// Ed25519. Most sign a list of checksums; Alpine signs each image instead. Apple publishes neither for macOS.
enum Signatures {
    /// Where the signature of a list is, and whose it has to be.
    enum Rule: Equatable, Sendable {
        /// In a file of its own, named as the list with this put after it.
        case detached(suffix: String, key: Key)
        /// Around the list, in the same file.
        case clearsigned(Key)
        /// Around a list that is published at another address than the folder's own.
        case clearsignedAt(URL, key: Key)
        /// Over the image itself, in a file named as the image with this put after it. The image is held to its list
        /// of checksums as well.
        case image(suffix: String, key: Key)
        /// signify's way: in the file of this name in the same folder, which holds the list too. One key may sign the
        /// lists of several folders, so the list must also name `holding`, which only this folder's does.
        case signify(file: String, key: String, holding: String)
    }

    /// An OpenPGP primary key, as the body of its public key packet, in base64. Its fingerprint is computed from that,
    /// so what is written here can be held against what the distribution publishes.
    struct Key: Equatable, Sendable {
        let packet: String

        var fingerprint: String {
            guard let body = Data(base64Encoded: packet, options: .ignoreUnknownCharacters) else { return "" }
            var hash = Insecure.SHA1()
            hash.update(data: Data([0x99, UInt8(truncatingIfNeeded: body.count >> 8),
                                    UInt8(truncatingIfNeeded: body.count)]))
            hash.update(data: body)
            return hash.finalize().map { String(format: "%02X", $0) }.joined()
        }
    }

    /// A signature over an image, fetched before the image is.
    struct Seal: Equatable, Sendable {
        let signature: Data
        let key: Key
    }

    /// What `installer`'s distribution signs, and with which key, if it signs anything. Each key is for the host, and
    /// where keys change with releases the folder, that the installer is fetched from.
    static func rule(for installer: Installer) -> Rule? {
        let path = installer.folder.path(percentEncoded: true)
        switch installer.folder.host() {
        case "cdimage.debian.org": return .detached(suffix: ".sign", key: debian)
        case "cdimage.ubuntu.com": return .detached(suffix: ".gpg", key: ubuntu)
        case "dl.fedoraproject.org" where path.contains("/releases/45/"): return .clearsigned(fedora45)
        case "release.archboot.com": return .detached(suffix: ".sig", key: archboot)
        case "dl-cdn.alpinelinux.org": return .image(suffix: ".asc", key: alpine)
        case "download.freebsd.org" where path.contains("/15.2/"):
            return .clearsignedAt(URL(string: "https://www.freebsd.org/releases/15.2R/checksums/"
                + "CHECKSUM.SHA256-FreeBSD-15.2-RELEASE-arm64-aarch64.asc")!, key: freebsd152)
        case "cdn.openbsd.org" where path.contains("/8.0/"): return .signify(file: "SHA256.sig", key: openbsd80, holding: "INSTALL.arm64")
        default: return nil
        }
    }

    /// DF9B 9C49 EAA9 2984 3258 9D76 DA87 E80D 6294 BE9B, "Debian CD signing key". From
    /// https://www.debian.org/CD/key-DA87E80D6294BE9B.txt, fingerprint as on https://www.debian.org/CD/verify.
    static let debian = Key(packet: """
        BE0kXpEBEADotFhQLHYo3KgoGE+Rr9wVEms+iQMIrUiYy0H66iGz8L8nw7D5X4wuvpx9OFG2rhEK1wQQYWpPeG26eYDXKJsGpWh1+GbQ
        Gp7xVb+kPQYZEUf0tCwi4nBE8gfufMaJF9u+p0oaVq0UohaZ5O7/Qj8NfWa+1v7xEq/p+LeO0OVB68SLlr4hrUCeHAYRiE707mocjZA7
        CGCRiY3hFGUVVGfkWYXd7d9J1vnfOJTXgEXbmtR/08NR1sUq+oq45dYea29VcS0Jq8tu8SF4eZvdYfp9Mf5/pB1yyjPc1M2xraoIWx9l
        mbrgm7+Ws4bUhf8wQHFzb5MzL45ta59PGtercUmdMgYlouZMSU0DxJ/ochA4/XU2dDYwh7TX1zhkJonBoRW0Jkdu3SyGoYnsSiEYzYpj
        zDLwt5HVo4w/RmC9ustZYajRulacvcRLkpOe/QJAlJsjHjtDAcZBkWc9eNiHnqMX8z5YB3VSYB6LSHh8RCb/NQq2gnIlRZAjPZ5ZeQAA
        DexBKpaMqxVP3YLKR2bQX1uoNa1kfWwXEQzMhHy9gWfTAWzmCWw/UjS80eObjrTZ+mR02yRMqoy1lPcviE1gd4qHUQTydESmKNeY/z7D
        RrJX/Oh6oxeL7rLk+/eCftDDUwI07FIas1FXM43JquRVri7hKStpm5o52pSrvr2IKJqLBwARAQAB
        """)

    /// 8439 38DF 228D 22F7 B374 2BC0 D94A A3F0 EFE2 1092, "Ubuntu CD Image Automatic Signing Key (2012)". From
    /// keyserver.ubuntu.com by that fingerprint, which Ubuntu's guide to verifying a download gives.
    static let ubuntu = Key(packet: """
        BE+tjmgBEAC7pKK78t89DW7mvMoSgiScLfPNF8/TSF380is0hFRL3dOmcXEfNsX26jtv8bdvvtkElB1fPwOntmqSAsrLOuURVQ6GSxH7
        IDU5QFfaTIsudtLR5YTlC3ZuOTOb1HWEK26fDRXuIWjhFDXJH3KLv+rSrq0+x7ZtH++CHq5XJWk7VUh/wWcGxZefs7+1HTivymhjXCOw
        QvqblzZ5MAec9i4QIXxkqX1HY7ryxGVdjj9lApOnoU5EcSYr08cm7xQEgrdDLAZFQxDYBLDuV6E6jKEfAfwZINSEe4Ocm82vtCF5K0Hi
        whFU09ky2yogbMuTTi2f8ibN8SbbhZDJlDPd2ZkkpsKNfIALmOiPhHGvXGmtg6FdzRUOSGirSm8tcakpS+d0/IElbD453sksxg6s3cTs
        7Q+PudaccyQ0BqatMnzmfxCVOotT65kVnmz2P+4Q0gRSQ/Zi9Inz+OrzWxtn6/Tdw+FMUwvBccxW1r88k6uVLz23jW/8jOuwnUp4JKmZ
        ta/U2UZKTyPyrvTYhp/zK332BEnxiRY4ZfQjA4Iwlw00l4pYBDLLc6TFJtLbDv859UCisXa8MtWYWrlM3YfGFs9k1WemML8u79g2DK8g
        3VPkD94Q5anqufEGm74K/keOmss8cQoBX9VPFMpS1mFCT+2UdGP0UvMlADct0aFnAwtb9QARAQAB
        """)

    /// 4F50 A611 4CD5 C697 6A7F 1179 655A 4B02 F577 861E, "Fedora (45)". From https://fedoraproject.org/fedora.gpg,
    /// fingerprint as on https://fedoraproject.org/security/. A new release has a new key.
    static let fedora45 = Key(packet: """
        BGiIvJgBEAD3LK442lirRR/SSY884GtAlFjC4VbtOW82pks44Nu/7sbWQOboA9kyCs69j/lCFKsq12yU+yk0rOSNHQT1aKwe64GOi9Mo
        kcOYK1gq0DtBvakl25o1pnBok+zuBUfwTQAsNTbevw1t5rdBJKusnuPPHjTnVdjVS9HU4QhZunI/7Y9QleX2oXkN2VFi0mhF2y8gU4Tv
        e0xxSTjfgYM6ObV3W9vMusxmAabvCfdcVPpy9iEZxyjwNL4Svkw3bt50plmnRuWRXA+P6R3SK/1XKBW/9jVr4bgs6d763VfVCMbKLpQv
        uWIX6/UUOEc9LDziEjxjNBPFfLq+N7kN8235B26fuj+3XM2OqLtRv4/bl0Mryn13VrJlhvdLSlmkjROlzywrGvZ/geqyqaSuEZMnWN6z
        nxV/qt8+tEHJXNFO882wHOLTq+5F6Bm/aJvdGxSffIFQyylcEzGaNgsH7AvkZPMqk2nMJ3y1KQx+LxdLM5hwGSexdaQ0wyW5DMH1Xn49
        J0nNE/IPWgBlRVAz146CNHMy0kR0J9dAUxg+1GeGKYnZ+q9mvs0782rFUqgJLq1gIBEVxYVh8eaO4u1wxWb+/LSx6OjZ7yFmZjN3c6V6
        7Fwql/0EONicQgI/2FyxLeYmQr19Cl3EY7b50Ql95RT5OqtAnqcYrzsjuv4n489F/ObRjwARAQAB
        """)

    /// 5B7E 3FB7 1B7F 1032 9A1C 03AB 771D F662 7EDF 681F, Tobias Powalowski, who makes Archboot. From
    /// keyserver.ubuntu.com by that fingerprint, which https://archboot.com/ gives.
    static let archboot = Key(packet: """
        BE4j2kMBCADIc5H8FTVyhxTV1ucwPYD16xFm2ksvoIxRqUU60OJSoUIN14J9aUrpa226P1MDnuUnnYeOq4OEP+N1I+CyfhhdldfaXMS5
        weEILDrWNSYof5R3y4gHc5cqTdoxqcw8VO4n9WDS9bYh2y8hXOutKpij+DKmdG7TD71dBIu3pIFACsTmN990LDzTdBn1gznmBHU3qEnY
        y6YNV62t9hHTh8I3i1Qty0diLfLXhHkmEP2hdZ2hAW8qkxXPSAgqzcij6bqzXaIEtPIPZq9g5yLIN5jq1zprSZ7rxkjYw9nRl/C0OYWz
        B2Fu8h4kwK9ay+Kb7uyVs8W+13kfPp/23akLKc1nABEBAAE=
        """)

    /// 0482 D840 22F5 2DF1 C4E7 CD43 293A CD09 07D9 495A, Natanael Copa, who signs Alpine's releases. From
    /// https://alpinelinux.org/keys/ncopa.asc, fingerprint as on https://alpinelinux.org/downloads/.
    static let alpine = Key(packet: """
        BFSIEDwBEADbib88gv1dBgeEez1TIh6A5lAzRl02JrdtYkDoPr5lQGYv0qKPlWpd3jgGe8n90krGmT9W2nooRdyZjZ6UPbhYSJ+tub6VuKcr
        twROXP2gNNqJA5j3vkXQ40725CVig7I3YCpzjsKRStwegZAelB8ZyC4zb15J7YvTVkd6qa/uuh8H21X2h/7IZJz50CMxyz8vkdyP2niIGZ4f
        Pi0cVtsg8l4phbNJ5PwFOLMYl0b5geKMviyRMxxQ33iNa9X+RcWeR751IQfax6xNcbOrxNRzfzm77fY4KzBezcnqJFnrl/p8qgBqGHKmrrcj
        v2MF7dCWHGAPm1/vdPPjUpOcEOH4uGvX7P4w2qQ0WLBTDDO47/BiuY9ADIwEF1afNXiJke4fmjDYMKA+HrnhocvI48VIX5C5+C5aJOKwN2EO
        pdXSvmsysTStgIc4ffcaYugfAIEn7ZdgcYmTlbIphHmOmOgt89J+6Kf9X6mVRmumI3cZWetf2FEVfS9v24C2c8NRw3LESoDT0iiWsCHcsixC
        YqqvjzJBJ0TSEIVCZepOOBp8lfMl4YEZBVMzOx558LzbF2eR/XEsr3AX7Ga1jDu2N5WzIOa0YvJl1xcQxc0RZumaMlZ81dV/uu8G2+HTrJMZ
        K933ov3pbxaZ38/CbCA90SBk5xqVqtTNAHpIkdGj90v2lwARAQAB
        """)

    /// 8256 3B84 D062 0EDC 0DFB 8641 3897 F2E2 2E65 AD3F, Colin Percival, FreeBSD's release engineer, who signed
    /// 15.2's checksums. Key and fingerprint from https://docs.freebsd.org/en/articles/pgpkeys/. A new release may
    /// have a new signer.
    static let freebsd152 = Key(packet: """
        BGWMSrYBEACdWRqDn3B3SKO7IG0/fGHYtfs26f3Q5QeAcasy1fQLniwGQWn5rlILhbCDK/jdNoDm5Zxq20eqyffoDNObCjnHgg4tGANdi+Rm
        Dy+7CDpE789H8dss9y7Pt5DlGGAXQQnthxush3EYS/Ctprd9UUL/lzOOLOU1aNtzB84tNrJBtcJmL7OYHfyTSNFxvedqJrrasejIQOLIt/DQ
        89BPzz+vsKHz7FJPXh3fsVkzLA00DJYcfkgxyABfJNA7U6yMwd4DVSdx/SsvfIDMVXnuUXCXswo106WPZbYGlZPpq0wW6iibtTerJix+8Aeu
        wXvl9O1p8yESK4ErkIxCnmghTSz+pdzjz/6xBRkdDM9VdZ0r+CzsaNXMpDOzFuKyjaiYBdgCLljbDnXIHFcqXenrZ7Xwkm09g/M4uVShpIUG
        2RYa6tsHSQoGCp3f2RZv1znfViKQFbbL83QjtPA20AhseZSYbHp1FPhXyy9J0wkGL16Le99g6gdGeIRE82BZjBjKGDkoyDPq+oDRSFl8Ntzm
        IKy+cfz00nViqcTF4bREXEawFGhlpO0XO9q8mijI9iFB6zaPBiSdJGBL5ML5qLTNCl8Zlf4m1TBvmRTqF/lzMHVXHidDoUhpSh/y3AFZ1KrY
        c27ztJQywDJPJPWPbtY8YhFLFs377gfP8WldsZjzp8nvoQARAQAB
        """)

    /// OpenBSD 8.0's base key. From openbsd/src on GitHub, etc/signify/openbsd-80-base.pub, so not from the mirror
    /// that serves the image. A new release has a new key.
    static let openbsd80 = "RWSMSt0erHTctUxq2JDAgQRo64ztikp8JvQeiSPte3NZ0Geou0TkTEiE"

    // MARK: - OpenPGP

    /// Whether one of the signatures in `signature`, armored or not, is `key`'s over exactly `data`.
    static func verifies(_ data: Data, signature: Data, key: Key) -> Bool {
        (try? signed(packets: unarmored(signature), type: 0, key: key) { $0(data) }) == true
    }

    /// The same over all of a file, read in pieces. Throws if it cannot be read.
    static func verifies(file: URL, signature: Data, key: Key) throws -> Bool {
        try signed(packets: unarmored(signature), type: 0, key: key) { try Installer.read(file, $0) }
    }

    /// The text of a clearsigned message, if `key` signed it. What stands outside the signed part is not returned.
    static func clearsigned(_ message: String, key: Key) -> String? {
        let lines = message.replacingOccurrences(of: "\r\n", with: "\n")
            .split(separator: "\n", omittingEmptySubsequences: false)
        guard let begin = lines.firstIndex(of: "-----BEGIN PGP SIGNED MESSAGE-----"),
            // The text starts after the first empty line, past the headers.
            let gap = lines[begin...].firstIndex(of: ""),
            let end = lines[gap...].firstIndex(of: "-----BEGIN PGP SIGNATURE-----") else { return nil }
        let text = lines[(gap + 1)..<end].map { line -> Substring in
            var line = line.hasPrefix("- ") ? line.dropFirst(2) : line
            while line.last == " " || line.last == "\t" { line = line.dropLast() }
            return line
        }
        let signature = Data(lines[end...].joined(separator: "\n").utf8)
        let canonical = Data(text.joined(separator: "\r\n").utf8)
        guard (try? signed(packets: unarmored(signature), type: 1, key: key, over: { $0(canonical) })) == true
        else { return nil }
        return text.joined(separator: "\n") + "\n"
    }

    /// The bytes of an armored signature, or `data` itself if it is not armored.
    private static func unarmored(_ data: Data) -> Data {
        guard data.starts(with: Data("-----".utf8)) else { return data }
        let lines = String(decoding: data, as: UTF8.self).replacingOccurrences(of: "\r\n", with: "\n")
            .split(separator: "\n", omittingEmptySubsequences: false)
        // Headers end at an empty line; the armor's own checksum begins with "=".
        guard let gap = lines.firstIndex(of: "") else { return Data() }
        let base64 = lines[(gap + 1)...].prefix { !$0.hasPrefix("=") && !$0.hasPrefix("-----") }.joined()
        return Data(base64Encoded: base64) ?? Data()
    }

    /// What is signed, handed piece by piece to what hashes it.
    private typealias Content = (_ take: (Data) -> Void) throws -> Void

    private static func signed(packets: Data, type: UInt8, key: Key, over content: Content) throws -> Bool {
        guard let body = Data(base64Encoded: key.packet, options: .ignoreUnknownCharacters),
            let public_ = rsaKey([UInt8](body)) else { return false }
        var rest = [UInt8](packets)[...]
        while let (tag, packet) = next(&rest) {
            if tag == 2, try verifies(content, packet: packet, type: type, key: public_) { return true }
        }
        return false
    }

    /// The next packet of `rest`: its tag and its body. Nil at the end, or for what is not a whole packet.
    private static func next(_ rest: inout ArraySlice<UInt8>) -> (UInt8, [UInt8])? {
        guard let header = rest.popFirst(), header & 0x80 != 0 else { return nil }
        let tag: UInt8
        let count: Int?
        if header & 0x40 != 0 {
            tag = header & 0x3f
            switch rest.popFirst() {
            case let first? where first < 192: count = Int(first)
            case let first? where first < 224: count = rest.popFirst().map { (Int(first) - 192) << 8 + Int($0) + 192 }
            case 255: count = number(&rest, bytes: 4)
            default: count = nil
            }
        } else {
            tag = (header >> 2) & 0x0f
            count = header & 3 == 3 ? nil : number(&rest, bytes: 1 << Int(header & 3))
        }
        guard let count, count <= rest.count else { return nil }
        let body = Array(rest.prefix(count))
        rest = rest.dropFirst(count)
        return (tag, body)
    }

    private static func number(_ rest: inout ArraySlice<UInt8>, bytes: Int) -> Int? {
        guard rest.count >= bytes else { return nil }
        let value = rest.prefix(bytes).reduce(0) { $0 << 8 | Int($1) }
        rest = rest.dropFirst(bytes)
        return value
    }

    /// A multiprecision integer: its length in bits, then its bytes.
    private static func integer(_ rest: inout ArraySlice<UInt8>) -> [UInt8]? {
        guard let bits = number(&rest, bytes: 2), (bits + 7) / 8 <= rest.count else { return nil }
        let value = Array(rest.prefix((bits + 7) / 8))
        rest = rest.dropFirst(value.count)
        return value
    }

    /// The RSA key of a version 4 public key packet, and the length of its modulus.
    private static func rsaKey(_ packet: [UInt8]) -> (SecKey, Int)? {
        // Version, four bytes of the time it was made, the algorithm.
        guard packet.count > 6, packet[0] == 4, packet[5] == 1 else { return nil }
        var rest = packet[6...]
        guard let modulus = integer(&rest), let exponent = integer(&rest) else { return nil }
        // PKCS #1: a SEQUENCE of the two INTEGERs, which DER keeps positive with a leading zero.
        func der(_ tag: UInt8, _ body: [UInt8]) -> [UInt8] {
            let n = body.count
            let length: [UInt8] = n < 128 ? [UInt8(n)]
                : n < 256 ? [0x81, UInt8(n)] : [0x82, UInt8(n >> 8), UInt8(n & 0xff)]
            return [tag] + length + body
        }
        func positive(_ value: [UInt8]) -> [UInt8] { der(2, (value.first ?? 0) & 0x80 != 0 ? [0] + value : value) }
        let encoded = Data(der(0x30, positive(modulus) + positive(exponent)))
        let attributes = [kSecAttrKeyType: kSecAttrKeyTypeRSA, kSecAttrKeyClass: kSecAttrKeyClassPublic] as CFDictionary
        guard let key = SecKeyCreateWithData(encoded as CFData, attributes, nil) else { return nil }
        return (key, modulus.count)
    }

    private static func verifies(_ content: Content, packet: [UInt8], type: UInt8, key: (SecKey, Int)) throws -> Bool {
        // Version 4, the type, RSA, the hash, and the subpackets that are signed along with the data.
        guard packet.count > 6, packet[0] == 4, packet[1] == type, packet[2] == 1 else { return false }
        var rest = packet[4...]
        guard let hashed = number(&rest, bytes: 2), hashed <= rest.count else { return false }
        rest = rest.dropFirst(hashed)
        guard let unhashed = number(&rest, bytes: 2), unhashed + 2 <= rest.count else { return false }
        rest = rest.dropFirst(unhashed + 2)
        guard var signature = integer(&rest), signature.count <= key.1 else { return false }
        signature.insert(contentsOf: repeatElement(0, count: key.1 - signature.count), at: 0)
        // What is hashed: the data, the packet up to the unsigned part, and a trailer that gives its length.
        let part = packet.prefix(6 + hashed)
        let trailer = [4, 0xff] + (0..<4).map { UInt8(truncatingIfNeeded: part.count >> (24 - 8 * $0)) }
        let tail = Data(part) + Data(trailer)
        let algorithm: SecKeyAlgorithm
        let digest: Data
        switch packet[3] {
        case 8: (algorithm, digest) = (.rsaSignatureDigestPKCS1v15SHA256, try hash(SHA256(), content, then: tail))
        case 10: (algorithm, digest) = (.rsaSignatureDigestPKCS1v15SHA512, try hash(SHA512(), content, then: tail))
        default: return false
        }
        return SecKeyVerifySignature(key.0, algorithm, digest as CFData, Data(signature) as CFData, nil)
    }

    private static func hash(_ start: some HashFunction, _ content: Content, then tail: Data) throws -> Data {
        var hash = start
        try content { hash.update(data: $0) }
        hash.update(data: tail)
        return Data(hash.finalize())
    }

    // MARK: - signify

    /// The list in a signify file that carries its own message, if `key` signed it.
    static func signifyMessage(_ file: Data, key: String) -> String? {
        // A comment, the signature, and then the message, byte for byte.
        let parts = file.split(separator: 0x0a, maxSplits: 2, omittingEmptySubsequences: false)
        guard parts.count == 3, let signature = Data(base64Encoded: Data(parts[1])), signature.count == 74,
            let public_ = Data(base64Encoded: key), public_.count == 42,
            // "Ed" and the number of the key.
            signature.prefix(10) == public_.prefix(10),
            let checker = try? Curve25519.Signing.PublicKey(rawRepresentation: public_.dropFirst(10)),
            checker.isValidSignature(signature.dropFirst(10), for: parts[2]) else { return nil }
        return String(decoding: parts[2], as: UTF8.self)
    }
}
