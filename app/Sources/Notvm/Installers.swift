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
    /// Matches the name of the file in the folder that lists checksums, if there is one.
    let sums: String?
    /// Roughly, to say before the server has been asked.
    let size: String

    /// What a machine made with it is called.
    var shortName: String { name.components(separatedBy: " (").first ?? name }

    static let all: [Installer] = [
        Installer(name: "Debian (network install)", system: .linux,
                  folder: URL(string: "https://cdimage.debian.org/debian-cd/current/arm64/iso-cd/")!,
                  pattern: #"debian-[0-9.]+-arm64-netinst\.iso"#, sums: "SHA256SUMS", size: "about 0.7 GB"),
        Installer(name: "Ubuntu Server 24.04 LTS", system: .linux,
                  folder: URL(string: "https://cdimage.ubuntu.com/releases/24.04/release/")!,
                  pattern: #"ubuntu-[0-9.]+-live-server-arm64\.iso"#, sums: "SHA256SUMS", size: "about 4 GB"),
        Installer(name: "Fedora Server (network install)", system: .linux,
                  folder: URL(string: "https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Server/aarch64/iso/")!,
                  pattern: #"Fedora-Server-netinst-aarch64-[0-9.-]+\.iso"#, sums: #"Fedora-Server-[0-9.-]+-aarch64-CHECKSUM"#,
                  size: "about 1.4 GB"),
        // Alpine lists each image's checksum in a file of its own, beside it.
        Installer(name: "Alpine Linux (standard)", system: .linux,
                  folder: URL(string: "https://dl-cdn.alpinelinux.org/alpine/latest-stable/releases/aarch64/")!,
                  pattern: #"alpine-standard-[0-9.]+-aarch64\.iso"#,
                  sums: #"alpine-standard-[0-9.]+-aarch64\.iso\.sha256"#, size: "about 0.4 GB"),
    ]

    /// The newest macOS this Mac can run. Where it is comes from Apple's framework rather than a folder's listing, and
    /// the installer itself checks that it is Apple's.
    static let macos = Installer(name: "macOS (newest for this Mac)", system: .macos,
                                 folder: URL(string: "https://updates.cdn-apple.com")!, pattern: "", sums: nil,
                                 size: "about 17 GB, and as much again or more once installed")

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

    /// The newest file in a folder's listing that matches. Names sort by version, so the last is the newest.
    static func newest(in listing: String, matching pattern: String) -> String? {
        guard let expression = try? Regex(pattern), let hrefs = try? Regex(#"href="([^"]+)""#) else { return nil }
        let names = listing.matches(of: hrefs).compactMap { $0.output[1].substring.map(String.init) }
        return names.filter { $0.wholeMatch(of: expression) != nil }
            .max { $0.compare($1, options: .numeric) == .orderedAscending }
    }

    /// The checksum of `file` in a list of them: lines of `hash  name` or `hash *name`, or `SHA256 (name) = hash`.
    static func checksum(of file: String, in sums: String) -> String? {
        for line in sums.split(separator: "\n") {
            let parts = line.split(separator: " ", omittingEmptySubsequences: true)
            if parts.count == 4, parts[0] == "SHA256", parts[1] == "(\(file))", parts[2] == "=", parts[3].count == 64 {
                return String(parts[3]).lowercased()
            }
            if parts.count == 2, parts[1].trimmingCharacters(in: CharacterSet(charactersIn: "*")) == file,
               parts[0].count == 64 {
                return String(parts[0]).lowercased()
            }
        }
        return nil
    }

    /// The SHA-256 of a file, read in pieces.
    static func sha256(of url: URL) throws -> String {
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        var hash = SHA256()
        while let chunk = try file.read(upToCount: 1 << 20), !chunk.isEmpty { hash.update(data: chunk) }
        return hash.finalize().map { String(format: "%02x", $0) }.joined()
    }
}
