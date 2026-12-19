import CryptoKit
import Foundation

/// An installer image that can be fetched: where its folder is, and how its file is named there.
struct Installer: Identifiable, Equatable, Sendable {
    var id: String { name }
    let name: String
    let system: Machine.System
    let folder: URL
    /// Matches the names of the files in the folder that are this installer.
    let pattern: String
    /// Where the checksums the image is held to are listed. Only Apple's restore images are without.
    let sums: Sums?
    /// Roughly, to say before the server has been asked.
    let size: String
    /// What to say of an installer that is not from the makers of the system it installs.
    var note: String? = nil
    /// A page on another host than the folder's, written by the same project, that lists the image's SHA-256 too. When
    /// there is one, the image is only offered if the two lists agree, so a mirror that serves a doctored image and a
    /// matching list is not enough.
    var confirmedBy: URL? = nil

    /// A list of checksums, and of which kind.
    enum Sums: Equatable, Sendable {
        /// SHA-256, in the file of the folder whose name matches.
        case sha256(String)
        /// BLAKE2b-512, in the file at this address, which names each image by its path from there.
        case blake2b(URL)
    }

    /// A published checksum, and so how the file's own is to be computed.
    enum Checksum: Equatable, Sendable {
        case sha256(String)
        case blake2b(String)

        func matches(_ file: URL) throws -> Bool {
            switch self {
            case .sha256(let hash): try Installer.sha256(of: file) == hash
            case .blake2b(let hash): try Installer.blake2b(of: file) == hash
            }
        }
    }

    /// What a machine made with it is called.
    var shortName: String { name.components(separatedBy: " (").first ?? name }

    static let all: [Installer] = [
        Installer(name: "Debian (network install)", system: .linux,
                  folder: URL(string: "https://cdimage.debian.org/debian-cd/current/arm64/iso-cd/")!,
                  pattern: #"debian-[0-9.]+-arm64-netinst\.iso"#, sums: .sha256("SHA256SUMS"),
                  size: "about 0.7 GB"),
        Installer(name: "Ubuntu Server 24.04 LTS", system: .linux,
                  folder: URL(string: "https://cdimage.ubuntu.com/releases/24.04/release/")!,
                  pattern: #"ubuntu-[0-9.]+-live-server-arm64\.iso"#, sums: .sha256("SHA256SUMS"),
                  size: "about 4 GB"),
        Installer(name: "Fedora Server (network install)", system: .linux,
                  folder: URL(string: "https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Server/aarch64/iso/")!,
                  pattern: #"Fedora-Server-netinst-aarch64-[0-9.-]+\.iso"#,
                  sums: .sha256(#"Fedora-Server-[0-9.-]+-aarch64-CHECKSUM"#),
                  size: "about 1.4 GB"),
        // Alpine lists each image's checksum in a file of its own, beside it.
        Installer(name: "Alpine Linux (standard)", system: .linux,
                  folder: URL(string: "https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/aarch64/")!,
                  pattern: #"alpine-standard-[0-9.]+-aarch64\.iso"#,
                  sums: .sha256(#"alpine-standard-[0-9.]+-aarch64\.iso\.sha256"#), size: "about 0.4 GB"),
        // Arch Linux itself is only for x86_64. Archboot, a community project, makes an installer of Arch Linux ARM,
        // and lists the checksums of its images a folder above them.
        Installer(name: "Arch Linux ARM (Archboot installer)", system: .linux,
                  folder: URL(string: "https://release.archboot.com/aarch64/latest/iso/")!,
                  pattern: #"archboot-[0-9.-]+-aarch64-ARCH-aarch64\.iso"#,
                  sums: .blake2b(URL(string: "https://release.archboot.com/aarch64/latest/b2sum.txt")!),
                  size: "about 0.5 GB",
                  note: String(localized: """
                      The Arch Linux ARM installer is made by Archboot, a community project, not by the Arch Linux ARM \
                      team.
                      """)),
        Installer(name: "FreeBSD (network install)", system: .custom,
                  folder: URL(string: "https://download.freebsd.org/releases/arm64/aarch64/ISO-IMAGES/15.2/")!,
                  pattern: #"FreeBSD-[0-9.]+-RELEASE-arm64-aarch64-bootonly\.iso"#,
                  sums: .sha256(#"CHECKSUM\.SHA256-FreeBSD-[0-9.]+-RELEASE-arm64-aarch64"#), size: "about 0.5 GB",
                  // The release announcement on freebsd.org prints the SHA-256 of each image of the release.
                  confirmedBy: URL(string: "https://www.freebsd.org/releases/15.2R/announce/")!),
        Installer(name: "OpenBSD (network install)", system: .custom,
                  folder: URL(string: "https://cdn.openbsd.org/pub/OpenBSD/8.0/arm64/")!,
                  pattern: #"miniroot[0-9]+\.img"#, sums: .sha256("SHA256"), size: "about 45 MB"),
    ]

    /// The newest macOS this Mac can run. Where it is comes from Apple's framework rather than a folder's listing, and
    /// the installer itself checks that it is Apple's.
    static let macos = Installer(name: "macOS (newest for this Mac)", system: .macos,
                                 folder: URL(string: "https://updates.cdn-apple.com")!, pattern: "", sums: nil,
                                 size: "about 17 GB, and as much again or more once installed")

    /// Those of `installers` whose name has all the words of `query` in it, in any order and whatever the case. All of
    /// them for a query of nothing.
    static func matching(_ query: String, in installers: [Installer]) -> [Installer] {
        let words = query.split(separator: " ").map { $0.lowercased() }
        guard !words.isEmpty else { return installers }
        return installers.filter { installer in
            let name = installer.name.lowercased()
            return words.allSatisfy(name.contains)
        }
    }

    /// Whether `response` came from the host that was asked. A list of checksums that was sent on to another host is
    /// not the distributor's own, so it is not believed; the image itself may be, because it is held to the list.
    static func answeredBy(_ asked: URL?, _ response: URL?) -> Bool {
        guard let asked = asked?.host()?.lowercased(), let response = response?.host()?.lowercased() else { return false }
        return asked == response
    }

    /// The address in what `notvm-mac latest` prints: a line of the version and where it is.
    static func restoreImage(in output: String) -> URL? {
        output.split(separator: "\n").compactMap { line -> URL? in
            let words = line.split(separator: " ")
            guard words.count == 2, let url = URL(string: String(words[1])), url.scheme == "https",
                  url.pathExtension == "ipsw" else { return nil }
            return url
        }.first
    }

    /// Where Microsoft gives out its ARM64 Windows 11 disk image: it asks for a click, so notvm cannot fetch it.
    static let windowsPage = URL(string: "https://www.microsoft.com/software-download/windows11arm64")!

    /// The newest file in a folder's listing that matches. Names sort by version, so the last is the newest. `path`
    /// is the folder's own, ending in a slash: some servers link to a file by its whole path rather than its name.
    static func newest(in listing: String, matching pattern: String, at path: String = "") -> String? {
        guard let expression = try? Regex(pattern), let hrefs = try? Regex(#"href="([^"]+)""#) else { return nil }
        // A link into another folder, or to another server, keeps its slashes and so matches no installer's pattern.
        let names = listing.matches(of: hrefs).compactMap { match -> String? in
            guard let link = match.output[1].substring else { return nil }
            return String(link.hasPrefix(path) ? link.dropFirst(path.count) : link)
        }
        return names.filter { $0.wholeMatch(of: expression) != nil }
            .max { $0.compare($1, options: .numeric) == .orderedAscending }
    }

    /// The checksum of `file` in a list of them: lines of `hash  name` or `hash *name`, or `SHA256 (name) = hash`,
    /// with the kind's own `tag` and number of `digits`. A list that gives the file two different ones gives none.
    static func checksum(of file: String, in sums: String, tag: String = "SHA256", digits: Int = 64) -> String? {
        var found: Set<String> = []
        for line in sums.split(separator: "\n") {
            let parts = line.split(separator: " ", omittingEmptySubsequences: true)
            let hash: Substring
            if parts.count == 4, parts[0] == tag, parts[1] == "(\(file))", parts[2] == "=" {
                hash = parts[3]
            } else if parts.count == 2, parts[1].trimmingCharacters(in: CharacterSet(charactersIn: "*")) == file {
                hash = parts[0]
            } else {
                continue
            }
            if hash.count == digits, hash.allSatisfy(\.isHexDigit) { found.insert(hash.lowercased()) }
        }
        return found.count == 1 ? found.first : nil
    }

    /// The SHA-256 of a file, read in pieces.
    static func sha256(of url: URL) throws -> String {
        var hash = SHA256()
        try read(url) { hash.update(data: $0) }
        return hex(hash.finalize())
    }

    /// The BLAKE2b-512 of a file, read in pieces.
    static func blake2b(of url: URL) throws -> String {
        var hash = BLAKE2b()
        try read(url) { hash.update(data: $0) }
        return hex(hash.finalize())
    }

    private static func read(_ url: URL, _ take: (Data) -> Void) throws {
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        while let chunk = try file.read(upToCount: 1 << 20), !chunk.isEmpty { take(chunk) }
    }

    private static func hex(_ digest: some Sequence<UInt8>) -> String {
        digest.map { String(format: "%02x", $0) }.joined()
    }
}
