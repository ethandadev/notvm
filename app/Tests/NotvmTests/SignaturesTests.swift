import CryptoKit
import Foundation
import Network
import Security
import Testing
import os

@testable import Notvm

/// Lists and signatures as the distributions served them in December 2026.
private let debianList = """
    ZjRlMDVmNjdiNWM3NGUzZmY3YjI0YzJhOGY4ODk5NjBmOWViMzFmZTBjMWFjODUxM2QyN2Q1NjU2OTU4YjZiMyAgZGViaWFuLTEzLjguMC1h
    cm02NC1uZXRpbnN0Lmlzbwo=
    """

private let debianSignature = """
    LS0tLS1CRUdJTiBQR1AgU0lHTkFUVVJFLS0tLS0KCmlRSXpCQUFCQ0FBZEZpRUUzNXVjU2VxcEtZUXlXSjEyMm9mb0RXS1V2cHNGQW1zQjN5
    OEFDZ2tRMm9mb0RXS1UKdnB0czNnLzhEUWhSUGRkOXZYckFPTEtrZ2N2ZlRzZkNXZjZYL3hEdTQ3Y1paQzkzbHF4R3FYeXA1ZTgzSVR2Ugo3
    ZGZLL090dG9MaHRVNmJXeEJEQ3BMU2hHdTd6dXRRYnRCL1VweStydmRPcWhXNHU1OWN2cUZRYWF4bXc2TTc5CkNHYkFIbWdjU0xPVUhrWHpV
    cFk3WlczMjQrZlVCYWI3OFZ4L1RvdW5wK0h6L09xWEFQdDNtNUhRSzJZVlpmUmYKK0FCK1FCWWZxblA3VXRua3ZLSEtIKzBDUzFWZG5ZdHFQ
    dmpNVUZwdlZiQnVUc1Q1TXpZZjBrSy82MS9xV3NxYgppSHhpd1M1MTNFZmR2dTdTRkxkN09Gbk5DMTdHaUtNRFlPZy9FMldNTmFkVWlMczU5
    NGxOaFBvdzZ4VEJZQlY5CmMrUkxhM1dObmdDR2ErVUxEemdVSWxWS3dNZWlCZ2ErNWw4cE5vRnZmM2s1OVdYVDFMNVBHdXF3bUhZb2dIWE0K
    dERLUFM1NlhyVS8wSW9WakNRT1M3QlpMdVpkYU5CU3RtbFhpRldEM2J2MFExbHljNUZ1eTg0czNUUXRGNTNSVwp1LzBWcVM5VnpMWFR5WUpK
    SHNQcDFSRlRLL29qZUloN3laUUFZdGl2RjhHcm9ObUQ0Qy9uTDBKcUF3d1kvSms3CmNmNzE2dzVKMFN0NnhwbFZEeUtpS0VQWitSL3d1NkUx
    dmd6LzBEQjNvaElSMFRMaUQwR1FHbUFmU3E3c3dhN3gKNm9YZVNvQk9rdWYzSUYxWmpPMEF3QVE2YWZnVUlwZ0V4Y09laDhpSHkxdkgyY1l2
    S3RrTDdKMk1nVFFrZWRmTgo5RlE2OGZVbkQ2ZHZ0ZlZDM2N4cUx1TUFKdHp1ZS9iaVBEa2dxUFpaSE9YVGVCS09oalE9Cj1SZmNVCi0tLS0t
    RU5EIFBHUCBTSUdOQVRVUkUtLS0tLQo=
    """

private let fedoraList = """
    LS0tLS1CRUdJTiBQR1AgU0lHTkVEIE1FU1NBR0UtLS0tLQpIYXNoOiBTSEEyNTYKCiMgRmVkb3JhLVNlcnZlci1kdmQtYWFyY2g2NC00NS0x
    LjQuaXNvOiA0MTQ1MzQ4NjA4IGJ5dGVzClNIQTI1NiAoRmVkb3JhLVNlcnZlci1kdmQtYWFyY2g2NC00NS0xLjQuaXNvKSA9IGU3ZWQ4ZjI0
    OTIxYTNkZDNhN2VjOWZiZmY5ZDMzMTZiZWYwZDU2OGQyOTQ2OGU1YTdjNWUyNzVhMWRlOWE1ODkKIyBGZWRvcmEtU2VydmVyLW5ldGluc3Qt
    YWFyY2g2NC00NS0xLjQuaXNvOiAxNDM2OTEzNjY0IGJ5dGVzClNIQTI1NiAoRmVkb3JhLVNlcnZlci1uZXRpbnN0LWFhcmNoNjQtNDUtMS40
    LmlzbykgPSAzMTFjYjlmYjM1YWEzOWI3ZGY1NzY4YzBjY2ZlZjU3MWE1MTVkNDcxZTgyNGFmMGQ4Y2JlOTZkZTY0NWRkZmU4Ci0tLS0tQkVH
    SU4gUEdQIFNJR05BVFVSRS0tLS0tCgppUUl6QkFFQkNBQWRGaUVFVDFDbUVVelZ4cGRxZnhGNVpWcExBdlYzaGg0RkFtcmxsRGtBQ2drUVpW
    cExBdlYzCmhoNHJBQS8vUnZnN0JENlh4VUNvclN6ckw3WGxpbGUzZmZiT0NqNkZlODd5SXRDbVR1OStVclFoSG1KZlg2ZVgKTHljUVBvZnBR
    QkZ4ZFlibURLc0JsalBpZmlTYlRkVzZHNTh5eTJLdGJUM1crWVJlM2RMWkdidk1VS3dkQ3p0Swo1SFhxWkdlQW1BUkVPVklaUDNhYjR1L1Vp
    SUFwTWlXeFBLRkFaV1NnMWtCNEZjRHhTemgvZldSdVF1S2Y5ZFRCCjlTakFhV3N3RktXaG54TzZCZXU3Z0htMjVWMkVHUDl0ekUrdC9YNlVy
    S3VTNUVYMFJvVGpXQ2p4MjZXOThYN1QKeThrT2pEMUZYSk9pblRvUWU1MGdubE9PVXc0clhndUJIM3IvQVVjOGdrMml1WlNVR2Q1ZkE3SkV3
    dEh3dEpkTApSakdVV0JSQ3hsdHNCSkQwa01PdG5lS1FNVkF5SDVYREEyNnUrd1Q2M0xPY2I2S1p3eTdFZ2xxd3FPM0x0L3pLCk84YzZuaVhD
    eXZqYmQ2aTF3dW4wS2pYenBmM080Y21HU0lvN1VQSkp1SXRoRFBEeWt6Q1g1SDNoTFJyNzN2NUwKb1hrY2tmVmpzLzBac0RhSXdYYlM1RUEy
    WTVYL3pEbExiN2duZVdoQ3VxRGxPYk93cE1lNGY3eW1SaUZ2NENXOQpteWIvdm1pM2hwc1VRc0Z1NEdodnZ1eTcrSXJUWnd3NlE0S2MybXpM
    WGl2TUlMUUczQ0hkZ3JVNFd1QThTcFpNCmRoTlZlRGJkM2toYnR6VVB1aWU4V29iOXNBc1pXYTVGUW5nVmVHZjFXOVFjRHRYVUtHMzhzQlhz
    WW16ZDZsUk0KTUI2WXRHK0psYXc1cGVuRXRST0lkYUhsaU5URjZoQ2pIR1F1NWFpeElmWlhseG45UE1NPQo9ZmFFVwotLS0tLUVORCBQR1Ag
    U0lHTkFUVVJFLS0tLS0K
    """

private let openbsdList = """
    dW50cnVzdGVkIGNvbW1lbnQ6IHZlcmlmeSB3aXRoIG9wZW5ic2QtODAtYmFzZS5wdWIKUldTTVN0MGVySFRjdFpqb29vbTltOWVIbnl5eVEy
    Rm5BcytNUk9TeXJLaWpjSWRSTzMwakY0VDY0cFRxSE16UGdLdUhGS0JIQStmUlFENnpNSldtSVR4WHdCbG4wUGxmaUEwPQpTSEEyNTYgKEJP
    T1RBQTY0LkVGSSkgPSA2MjBmOThiZmI4MmY1YzQ5MTZkZGZkZTBhYmZhNDhkYzk1YjVjZjEwODI0M2UyMjY1OWJjYzFhOTFjYTM4ZDBjClNI
    QTI1NiAoQlVJTERJTkZPKSA9IDg0OWQzYzVhZDM0NzNlOWE1OGM4YTg5YjlmNDBjN2YyYmM2MzM4ZjM3YzBlMDkzNTJkOWNkOWU1OTRlYzM3
    NzAKU0hBMjU2IChJTlNUQUxMLmFybTY0KSA9IDBhZWI1NjgyMjZiM2MxZTkxYWUyNmNiOTQ0MDQ3ZWMzYmNlMDZmMmQ3MjY5YmYzNmUwMGZh
    MjhkZDhlOTVjNmEKU0hBMjU2IChiYXNlODAudGd6KSA9IDkyY2ZlZGEzZGEyMWQxNGYxMGYwNjg3ZDE5NGEzYTZlYzk5ZmJmODkxNDBmOTI3
    MzY5ZTM3ZjkxN2NhMzVlZDkKU0hBMjU2IChic2QpID0gMzYxYmMzOTJlYzIxMjRjMzM0ZGYzMjRhZDljZWYzNDQ4MjY5NjNkZmMxMDE5Yjg4
    MTQ2YzMxZWU0MjJkY2IwNgpTSEEyNTYgKGJzZC5tcCkgPSA0YTA4NDg0MjdiZTgxNDc2NmRlNDgyZGNmYmRlMjNmMTE2YjQ3ZWFhNGRkOTY2
    YzNlMTM2NTc0OWJkZDQzOWIxClNIQTI1NiAoYnNkLnJkKSA9IGMyMjMxOGRmZDRlYTJhYTkzMjI3YzAwYWZmOTM5NDg2ZGNlYzllMjMwZmYw
    YmRiMDJhZGZjZjk3YTg1NjZlZmMKU0hBMjU2IChjZDgwLmlzbykgPSAyNjk3ZDdjODg4ZWM2OWI4MzE4ZDg0NjA0MWIzZDZkZTI4YzM3NWQx
    YWFjMDM4MTY2MWIwNmJhNmFjNTMzMTQwClNIQTI1NiAoY29tcDgwLnRneikgPSA3NTUyZWFmNmVlNmM2MDdhM2ZiMTc0ZTBhNzdlZmNkNDBh
    YTZjNjI1NDA4ODQwNjljZjJkZmZjN2I4YzBjMTBkClNIQTI1NiAoZ2FtZTgwLnRneikgPSA2YjRjMGU1YTNkMDkwOWQ4YzBmZGMwNTYyMDdj
    MTFjNmNlODBjM2NkODYwNzFjMzBlOWVlOWE0NDliMmI0ZDczClNIQTI1NiAoaW5zdGFsbDgwLmltZykgPSA5NDFhMjFjNDNjZjViNGY1ODQz
    NWY5N2UzNDU0MWMxMjVkZWRjZGExNDYxNTUzMjQ2YjU1MWU3OWNhOWE2OTNmClNIQTI1NiAoaW5zdGFsbDgwLmlzbykgPSA2NDQ5YTY1N2Qw
    MjFlMDAwY2ViYjUwOTg3NTM1YjNkZWM2OTg4ZWRjNjU5MDgxMDdiNDJhNDJjMmY5NWMzZjZiClNIQTI1NiAobWFuODAudGd6KSA9IDkyOTU3
    NWYzOTU0ZWZmYzhkYWZlM2NhZTI1YmY2NjU3YmYwYjIzN2FkN2M5ZDY2MzJkMzQ2OGZkNDFmOWI1NTEKU0hBMjU2IChtaW5pcm9vdDgwLmlt
    ZykgPSAzMGU3NmZhNzYxNmMwY2RhMGUzNTE0ZDM0MWZmYTVhMjFiMWI5ZWZiNWM3MTgyMGI1M2E2M2IxNWMzMDUyOTZkClNIQTI1NiAoeGJh
    c2U4MC50Z3opID0gM2FmMzgzMzZkZTllMDM1NmFmODAzNzIzYjI4YTNhZjY3NDhjODcwMDE5MTQ3NTA3ZTI3MDFmODFjMTFkMTRlNgpTSEEy
    NTYgKHhmb250ODAudGd6KSA9IGMyNjlmYmE4MWEwZGVhNDA0M2VhYTVhM2IzNTZkYmY2ZGQ4OTgxMDM4MGUyZWFjNDQyOGY5YWZhYmJjMTZh
    MTYKU0hBMjU2ICh4c2VydjgwLnRneikgPSBjMjI1YmM4N2U3MzI4MzExMWViZTI5M2VkNjk0NjdhZjY4ODI2NzlhZjJiYzg4NjI4MTg1Mjgz
    NmQ0MDIwZDU5ClNIQTI1NiAoeHNoYXJlODAudGd6KSA9IDViNjU5N2NkZTg1ODc2NTczNzU5ZWZjYjJiNTkzZjY3MmFiMWRhZTc4MDY5MTZk
    ZThhNjE5ZDQ4ODAwNmI2NGMK
    """

/// A file in `Tests/Signed`, as its distribution served it.
private func served(_ name: String) throws -> Data {
    try Data(contentsOf: URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("Signed/\(name)"))
}

/// The same with one bit of one byte turned over.
private func changed(_ data: Data, at index: Int) -> Data {
    var data = data
    data[data.startIndex + index] ^= 1
    return data
}

private func bytes(_ base64: String) -> Data { Data(base64Encoded: base64, options: .ignoreUnknownCharacters)! }

@Test func thePinnedKeysAreTheOnesTheirDistributionsPublish() {
    #expect(Signatures.debian.fingerprint == "DF9B9C49EAA9298432589D76DA87E80D6294BE9B")
    #expect(Signatures.ubuntu.fingerprint == "843938DF228D22F7B3742BC0D94AA3F0EFE21092")
    #expect(Signatures.fedora45.fingerprint == "4F50A6114CD5C6976A7F1179655A4B02F577861E")
    #expect(Signatures.archboot.fingerprint == "5B7E3FB71B7F10329A1C03AB771DF6627EDF681F")
    #expect(Signatures.alpine.fingerprint == "0482D84022F52DF1C4E7CD43293ACD0907D9495A")
    #expect(Signatures.freebsd152.fingerprint == "82563B84D0620EDC0DFB86413897F2E22E65AD3F")
}

@Test func theInstallersWhoseDistributionsSignTheirListsAreHeldToIt() {
    let signed = Installer.all.filter { Signatures.rule(for: $0) != nil }.map(\.shortName)
    // All of them: a new one without a signature has to be a decision, and says so where it is offered.
    #expect(signed == Installer.all.map(\.shortName))
    #expect(Signatures.rule(for: Installer.macos) == nil)
}

@Test func debiansSignatureHoldsItsListAndNothingElse() {
    let (list, signature) = (bytes(debianList), bytes(debianSignature))
    #expect(Signatures.verifies(list, signature: signature, key: Signatures.debian))
    #expect(!Signatures.verifies(list + Data("\n".utf8), signature: signature, key: Signatures.debian))
    #expect(!Signatures.verifies(list, signature: signature, key: Signatures.ubuntu))
    for broken in [Data(), Data("-----BEGIN PGP SIGNATURE-----\n\nAAAA\n".utf8), Data([0xc2, 0xff, 0xff])] {
        #expect(!Signatures.verifies(list, signature: broken, key: Signatures.debian))
    }
}

@Test func onlyTheSignedPartOfFedorasListIsRead() throws {
    let file = String(decoding: bytes(fedoraList), as: UTF8.self)
    let added = "SHA256 (evil.iso) = \(String(repeating: "0", count: 64))\n"
    let list = try #require(Signatures.clearsigned(added + file + added, key: Signatures.fedora45))
    #expect(Installer.checksum(of: "Fedora-Server-netinst-aarch64-45-1.4.iso", in: list) != nil)
    #expect(!list.contains("evil"))
    #expect(Signatures.clearsigned(file.replacingOccurrences(of: "netinst", with: "netlnst"),
                                   key: Signatures.fedora45) == nil)
    #expect(Signatures.clearsigned("no signature here", key: Signatures.fedora45) == nil)
}

@Test func openBSDsSignatureCarriesItsList() throws {
    let file = bytes(openbsdList)
    let list = try #require(Signatures.signifyMessage(file, key: Signatures.openbsd80))
    #expect(Installer.checksum(of: "miniroot80.img", in: list) != nil)
    #expect(Installer.checksum(of: "INSTALL.arm64", in: list) != nil)
    #expect(Signatures.signifyMessage(file + Data("x".utf8), key: Signatures.openbsd80) == nil)
    #expect(Signatures.signifyMessage(Data(list.utf8), key: Signatures.openbsd80) == nil)
}

@Test(arguments: [("ubuntu-24.04-SHA256SUMS", ".gpg", Signatures.ubuntu),
                  ("archboot-b2sum.txt", ".sig", Signatures.archboot)])
func aDetachedSignatureHoldsItsListAndNothingElse(name: String, suffix: String, key: Signatures.Key) throws {
    let (list, signature) = (try served(name), try served(name + suffix))
    #expect(Signatures.verifies(list, signature: signature, key: key))
    for index in [0, list.count / 2, list.count - 1] {
        #expect(!Signatures.verifies(changed(list, at: index), signature: signature, key: key))
    }
    #expect(!Signatures.verifies(list, signature: signature, key: Signatures.debian))
}

@Test func freeBSDsSignedChecksumsAreReadOnlyAsSigned() throws {
    let file = String(decoding: try served("freebsd-15.2-SHA256.asc"), as: UTF8.self)
    let list = try #require(Signatures.clearsigned(file, key: Signatures.freebsd152))
    let image = "FreeBSD-15.2-RELEASE-arm64-aarch64-bootonly.iso"
    #expect(Installer.checksum(of: image, in: list)
        == "b4a815bb411b90dc5a2665c3ef2370a06c753fae7e5bdda8f1f7da64a52d8dd9")
    #expect(Signatures.clearsigned(file.replacingOccurrences(of: "b4a815", with: "b4a816"),
                                   key: Signatures.freebsd152) == nil)
    #expect(Signatures.clearsigned(file, key: Signatures.alpine) == nil)
}

/// The image is too large to keep here: set `NOTVM_ALPINE_ISO` to its path to check Alpine's own signature over it.
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_ALPINE_ISO"] != nil))
func alpinesSignatureHoldsItsImageAndNothingElse() throws {
    let image = URL(fileURLWithPath: try #require(ProcessInfo.processInfo.environment["NOTVM_ALPINE_ISO"]))
    let signature = try served("alpine-standard-3.25.1-aarch64.iso.asc")
    #expect(try Signatures.verifies(file: image, signature: signature, key: Signatures.alpine))
    #expect(try !Signatures.verifies(file: image, signature: signature, key: Signatures.freebsd152))
    let copy = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.copyItem(at: image, to: copy)
    defer { try? FileManager.default.removeItem(at: copy) }
    let file = try FileHandle(forWritingTo: copy)
    try file.seekToEnd()
    try file.write(contentsOf: Data([0]))
    try file.close()
    #expect(try !Signatures.verifies(file: copy, signature: signature, key: Signatures.alpine))
}

/// An OpenPGP key of this run's own, to sign what no distribution has signed.
struct Signer {
    private let secret: SecKey
    let key: Signatures.Key

    init() throws {
        secret = try #require(SecKeyCreateRandomKey(
            [kSecAttrKeyType: kSecAttrKeyTypeRSA, kSecAttrKeySizeInBits: 2048] as CFDictionary, nil))
        let open = try #require(SecKeyCopyPublicKey(secret))
        let der = [UInt8](try #require(SecKeyCopyExternalRepresentation(open, nil)) as Data)
        // PKCS #1 of a 2048-bit key: a SEQUENCE, then the modulus and the exponent, each an INTEGER.
        #expect(Array(der[4..<9]) == [0x02, 0x82, 0x01, 0x01, 0x00])
        let modulus = Array(der[9..<265]), exponent = Array(der[267...])
        let packet: [UInt8] = [4, 0, 0, 0, 0, 1] + Self.integer(modulus) + Self.integer(exponent)
        key = Signatures.Key(packet: Data(packet).base64EncodedString())
    }

    /// A detached signature over `data`: version 4, RSA with SHA-256, and no subpackets.
    func signature(over data: Data) throws -> Data {
        let head: [UInt8] = [4, 0, 1, 8, 0, 0]
        let digest = Data(SHA256.hash(data: data + head + [4, 0xff, 0, 0, 0, 6]))
        let signed = [UInt8](try #require(SecKeyCreateSignature(
            secret, .rsaSignatureDigestPKCS1v15SHA256, digest as CFData, nil)) as Data)
        let body = head + [0, 0, digest[0], digest[1]] + Self.integer(signed)
        // A packet of the new format, its length in five bytes.
        return Data([0xc2, 0xff, 0, 0, UInt8(body.count >> 8), UInt8(body.count & 0xff)] + body)
    }

    private static func integer(_ value: [UInt8]) -> [UInt8] {
        let bytes = Array(value.drop { $0 == 0 })
        let bits = bytes.count * 8 - (bytes.first?.leadingZeroBitCount ?? 0)
        return [UInt8(bits >> 8), UInt8(bits & 0xff)] + bytes
    }
}
