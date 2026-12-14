import Foundation
import Testing

@testable import Notvm

/// Rows of the listing and lines of the list of checksums as release.archboot.com served them in December 2026.
private let listing = #"""
    <div id="table-list"><table id="table-content"><thead class="t-header"><tr><th class="colname" aria-sort="ascending"><a class="name" href="?ND"  onclick="return false"">Name</a></th><th class="colname" data-sort-method="number"><a href="?MA"  onclick="return false"">Last Modified</a></th><th class="colname" data-sort-method="number"><a href="?SA"  onclick="return false"">Size</a></th></tr></thead>
    <tr data-sort-method="none"><td><a href="/aarch64/latest/"><img class="icon" src="/_autoindex/assets/icons/corner-left-up.svg" alt="Up">Parent Directory</a></td><td></td><td></td></tr>
    <tr><td data-sort="archboot-2026.12.11-02.31-7.3.8-2-aarch64-arch-aarch64.iso"><a href="/aarch64/latest/iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-aarch64.iso"><img class="icon" src="/_autoindex/assets/icons/file.svg" alt="File">archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-aarch64.iso</a></td><td data-sort="1796952961">2026-12-11 01:36</td><td data-sort="500428800"> 488700k</td></tr>
    <tr><td data-sort="archboot-2026.12.11-02.31-7.3.8-2-aarch64-arch-aarch64.iso.sig"><a href="/aarch64/latest/iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-aarch64.iso.sig"><img class="icon" src="/_autoindex/assets/icons/file.svg" alt="File">archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-aarch64.iso.sig</a></td><td data-sort="1796952961">2026-12-11 01:36</td><td data-sort="310">      1k</td></tr>
    <tr><td data-sort="archboot-2026.12.11-02.31-7.3.8-2-aarch64-arch-latest-aarch64.iso"><a href="/aarch64/latest/iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-latest-aarch64.iso"><img class="icon" src="/_autoindex/assets/icons/file.svg" alt="File">archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-latest-aarch64.iso</a></td><td data-sort="1796952961">2026-12-11 01:36</td><td data-sort="311498752"> 304198k</td></tr>
    <tr><td data-sort="archboot-2026.12.11-02.31-7.3.8-2-aarch64-arch-latest-aarch64.iso.sig"><a href="/aarch64/latest/iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-latest-aarch64.iso.sig"><img class="icon" src="/_autoindex/assets/icons/file.svg" alt="File">archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-latest-aarch64.iso.sig</a></td><td data-sort="1796952961">2026-12-11 01:36</td><td data-sort="310">      1k</td></tr>
    <tr><td data-sort="archboot-2026.12.11-02.31-7.3.8-2-aarch64-arch-local-aarch64.iso"><a href="/aarch64/latest/iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-local-aarch64.iso"><img class="icon" src="/_autoindex/assets/icons/file.svg" alt="File">archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-local-aarch64.iso</a></td><td data-sort="1796952961">2026-12-11 01:36</td><td data-sort="1064480768">1039532k</td></tr>
    <tr><td data-sort="archboot-2026.12.11-02.31-7.3.8-2-aarch64-arch-local-aarch64.iso.sig"><a href="/aarch64/latest/iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-local-aarch64.iso.sig"><img class="icon" src="/_autoindex/assets/icons/file.svg" alt="File">archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-local-aarch64.iso.sig</a></td><td data-sort="1796952961">2026-12-11 01:36</td><td data-sort="310">      1k</td></tr>
    """#

private let b2sums = """
    BLAKE2b (Release.txt) = fa8b85d898ad96e998d413fd7a11056890adac8f962e1e0b0ae70b9622f134336967cb87c81ee6668cbe77f8136467e7ccdc5fb973cc9a8f3d25f9947c31e7a3
    BLAKE2b (iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-aarch64.iso) = 1e07158c5b834516c3f2992887faa36b24128fb591ad89c296ad9e74255b216f5d8401bb36aae363333441554951db2762c0f46291a47342dfee357a56ff22fe
    BLAKE2b (iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-aarch64.iso.sig) = 17e9b13a910190b45eea21405408a95b14a023b5c46a52ced970d8e13d5837a8090c9c0a18ae33edd88a7e4820dc6f80901a22d5a1480dde7a0b58adda447812
    BLAKE2b (iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-latest-aarch64.iso) = 0a97eddd02857b9d2ea0f8e2715a3f6e29e2674bea57005c9e9a6dd2bc7964f9f57d1cfb0eeb15b576a0d1d799e943a41cde0b67c17cdbdf382fa0a90bcbf67f
    BLAKE2b (iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-latest-aarch64.iso.sig) = 2e77b069f13c6ea489873e92bc3f311a081cc1bd9f7dfe251659179b2b82de64440b6893ff90eed143e663360162337edc6f59927291f394e4070238832826ec
    BLAKE2b (iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-local-aarch64.iso) = 0c88300370ddd4a1aa39fdb788e7e35105af625df156dbdedd134acfc4bd023e52baf2ae653c6a32ca345cebd0540112eb7dcd800a0b03cd09809c7622f02e64
    BLAKE2b (iso/archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-local-aarch64.iso.sig) = 341e7f5a3c87a2bb7c09792f59a7bed871873fe2b609569d82808542dec36341b254df268acb71725edcd3042bb72e404ab7f0a1b17048b36c5d093c1f776374
    """

private var arch: Installer { Installer.all.first { $0.name.hasPrefix("Arch") }! }

/// The path of the folder the listing is of.
private let folder = "/aarch64/latest/iso/"

@Test func theArchInstallerIsPickedFromArchbootsListing() {
    #expect(Installer.newest(in: listing, matching: arch.pattern, at: folder)
        == "archboot-2026.12.11-02.31-7.3.8-2-aarch64-ARCH-aarch64.iso")
    // Neither of the other two images, whose names are newer by the same count, nor a signature.
    for other in ["ARCH-latest-aarch64.iso", "ARCH-local-aarch64.iso", "ARCH-aarch64.iso.sig"] {
        let only = #"<a href="/aarch64/latest/iso/archboot-2027.01.01-02.31-7.4.0-1-aarch64-\#(other)">x</a>"#
        #expect(Installer.newest(in: only, matching: arch.pattern, at: folder) == nil, "\(other)")
    }
}

@Test func aLinkThatLeavesTheFolderIsNotAnImage() {
    let name = "archboot-2027.01.01-02.31-7.4.0-1-aarch64-ARCH-aarch64.iso"
    for link in [
        "https://elsewhere.example/aarch64/latest/iso/\(name)", "//elsewhere.example/aarch64/latest/iso/\(name)",
        "/aarch64/2027.01/iso/\(name)", "/aarch64/latest/iso/../../\(name)", "/aarch64/latest/iso/old/\(name)",
        "../\(name)", "\(name)/", "/\(name)",
    ] {
        let only = #"<a href="\#(link)">x</a>"#
        #expect(Installer.newest(in: only, matching: arch.pattern, at: folder) == nil, "\(link)")
        // Nor does it win over one that is in the folder.
        let both = listing + only
        #expect(Installer.newest(in: both, matching: arch.pattern, at: folder)?.hasPrefix("archboot-2026.12.11") == true,
                "\(link)")
    }
}

@Test func aListThatDisagreesWithItselfGivesNoChecksum() {
    let one = String(repeating: "a", count: 128), two = String(repeating: "b", count: 128)
    func read(_ sums: String) -> String? {
        Installer.checksum(of: "iso/a.iso", in: sums, tag: "BLAKE2b", digits: 128)
    }
    #expect(read("BLAKE2b (iso/a.iso) = \(one)\nBLAKE2b (iso/a.iso) = \(two)\n") == nil)
    #expect(read("BLAKE2b (iso/a.iso) = \(one)\n\(two)  iso/a.iso\n") == nil)
    // The same one said twice is no disagreement.
    #expect(read("BLAKE2b (iso/a.iso) = \(one)\n\(one.uppercased()) *iso/a.iso\n") == one)
    // Too short, too long, and not hexadecimal.
    for bad in [String(one.dropLast()), one + "a", String(repeating: "g", count: 128), ""] {
        #expect(read("BLAKE2b (iso/a.iso) = \(bad)\n") == nil, "\(bad)")
    }
}

@Test func theArchInstallersChecksumIsReadFromArchbootsList() throws {
    let name = try #require(Installer.newest(in: listing, matching: arch.pattern, at: folder))
    let hash = try #require(Installer.checksum(of: "iso/\(name)", in: b2sums, tag: "BLAKE2b", digits: 128))
    #expect(hash.hasPrefix("1e07158c5b834516") && hash.hasSuffix("a56ff22fe") && hash.count == 128)
    // Only by the path the list gives it, and only as the kind of checksum it says it is.
    #expect(Installer.checksum(of: name, in: b2sums, tag: "BLAKE2b", digits: 128) == nil)
    #expect(Installer.checksum(of: "iso/\(name)", in: b2sums) == nil)
    #expect(Installer.checksum(of: "iso/\(name)", in: b2sums, digits: 128) == nil)
}

@Test func theArchInstallerSaysWhoMakesIt() {
    #expect(arch.shortName == "Arch Linux ARM")
    #expect(arch.name.contains("Archboot"))
    #expect(arch.note?.contains("not by the Arch Linux ARM team") == true)
    #expect(arch.sums == .blake2b(URL(string: "https://release.archboot.com/aarch64/latest/b2sum.txt")!))
}

/// Bytes that do not repeat with the block size.
private func pattern(_ count: Int) -> Data { Data((0..<count).map { UInt8($0 % 251) }) }

private func digest(_ pieces: [Data]) -> String {
    var hash = BLAKE2b()
    for piece in pieces { hash.update(data: piece) }
    return hash.finalize().map { String(format: "%02x", $0) }.joined()
}

/// As Python's `hashlib.blake2b` computes them, which is also what `b2sum` prints.
private let vectors: [(Int, String)] = [
    (0,
     "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce"),
    (1,
     "2fa3f686df876995167e7c2e5d74c4c7b6e48f8068fe0e44208344d480f7904c36963e44115fe3eb2a3ac8694c28bcb4f5a0f3276f2e79487d8219057a506e4b"),
    (127,
     "b6292669ccd38d5f01caae96ba272c76a879a45743afa0725d83b9ebb26665b731f1848c52f11972b6644f554c064fa90780dbbbf3a89d4fc31f67df3e5857ef"),
    (128,
     "2319e3789c47e2daa5fe807f61bec2a1a6537fa03f19ff32e87eecbfd64b7e0e8ccff439ac333b040f19b0c4ddd11a61e24ac1fe0f10a039806c5dcc0da3d115"),
    (129,
     "f59711d44a031d5f97a9413c065d1e614c417ede998590325f49bad2fd444d3e4418be19aec4e11449ac1a57207898bc57d76a1bcf3566292c20c683a5c4648f"),
    (255,
     "fe2c02da499516b0e9fb2dd70c49eb3629039f632e20a880946fb7bc97a7ab09deb7d48774d7f0648141c9d9ede19ae6e0dbf07863a128cf4b00195f0f179f74"),
    (256,
     "93463ac058b6163eb43be3f5bb32b28541498f4e3366f1effe253ad44e1e076e41c3616046027c82a7124f8f4746668ad10b12e8e25a95ac8f3151df01cd5a93"),
    (257,
     "9ca40e2ddee9436dbbd08efc65dbaf4870059f5eb3d76efd20241ae5bf13c60f250b882ea5c564838257a3fc95c496819ace2c6490b55b268535208dfc31822c"),
    (384,
     "341ed9e809e36bd2017e29c12c46fd0bc0684e7f0f4cdcde4da7bc8de96248a8aa4f2086392d29ef8ccf3bc17ded4eff49be2524f9e275d4481f18e211dee384"),
]

@Test func blake2bAgreesWithOtherImplementationsAtTheEdgesOfItsBlocks() {
    for (count, expected) in vectors {
        #expect(digest([pattern(count)]) == expected, "\(count) bytes")
    }
    #expect(digest([Data("abc".utf8)])
        == "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923")
}

@Test func blake2bDoesNotCareHowTheBytesArrive() {
    let whole = pattern(384), expected = vectors[8].1
    for size in [1, 7, 63, 127, 128, 129, 200, 256, 383] {
        let pieces = stride(from: 0, to: whole.count, by: size).map { whole[$0..<min($0 + size, whole.count)] }
        #expect(digest(pieces) == expected, "in pieces of \(size)")
    }
    #expect(digest([Data(), whole.prefix(128), Data(), whole.dropFirst(128), Data()]) == expected)
}

/// More than two of the pieces a file is read in.
@Test func aFilesBlake2bIsComputedInPieces() throws {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("blake2b-\(UUID().uuidString)")
    try pattern((2 << 20) + 3).write(to: file)
    defer { try? FileManager.default.removeItem(at: file) }
    let expected = "c77b694d1dc8375e9c473b19d401fc6f9b664a88eb20a69927803ff9a7ec1bcf74896fd4238401fa19954a930488e2292cedde28c68484d68bc23a543c6e3946"
    #expect(try Installer.blake2b(of: file) == expected)
    #expect(try Installer.Checksum.blake2b(expected).matches(file))
    #expect(try !Installer.Checksum.sha256(expected).matches(file))
    #expect(try !Installer.Checksum.blake2b(String(repeating: "0", count: 128)).matches(file))
}
