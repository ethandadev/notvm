import CryptoKit
import Foundation
import Network
import Testing
import os

@testable import Notvm

@Test func aDownloadSaysHowFarItHasGot() async throws {
    let body = Data(repeating: 7, count: 4 << 20)
    let listener = try NWListener(using: .tcp, on: .any)
    listener.newConnectionHandler = { connection in
        connection.start(queue: .global())
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { _, _, _, _ in
            let head = "HTTP/1.1 200 OK\r\nContent-Length: \(body.count)\r\nConnection: close\r\n\r\n"
            connection.send(content: Data(head.utf8) + body, isComplete: true, completion: .contentProcessed { _ in
                connection.cancel()
            })
        }
    }
    let port = await withCheckedContinuation { continuation in
        listener.stateUpdateHandler = { state in
            if case .ready = state { continuation.resume(returning: listener.port!.rawValue) }
        }
        listener.start(queue: .global())
    }
    defer { listener.cancel() }

    let told = OSAllocatedUnfairLock(initialState: [Int64]())
    let file = try await Downloads.download(URL(string: "http://127.0.0.1:\(port)/image")!) { done, total in
        #expect(total == Int64(body.count))
        told.withLock { $0.append(done) }
    }
    defer { try? FileManager.default.removeItem(at: file) }

    #expect(try Data(contentsOf: file) == body)
    let steps = told.withLock { $0 }
    #expect(steps.last == Int64(body.count))
    #expect(steps == steps.sorted())
}

/// A distributor's server: a listing, a list of checksums and an image, on this Mac.
private func server(_ files: [String: Data]) async throws -> (NWListener, URL, OSAllocatedUnfairLock<[String]>) {
    try await server { files }
}

/// The same, with files that can change while it runs. `headers` are lines sent with every answer.
private func server(
    headers: String = "", _ serving: @escaping @Sendable () -> [String: Data]
) async throws -> (NWListener, URL, OSAllocatedUnfairLock<[String]>) {
    let listener = try NWListener(using: .tcp, on: .any)
    let asked = OSAllocatedUnfairLock(initialState: [String]())
    listener.newConnectionHandler = { connection in
        connection.start(queue: .global())
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, _, _ in
            let words = String(decoding: data ?? Data(), as: UTF8.self).split(separator: " ")
            guard words.count > 1 else { return connection.cancel() }
            asked.withLock { $0.append("\(words[0]) \(words[1])") }
            let body = serving()[String(words[1])]
            let head = "HTTP/1.1 \(body == nil ? "404 Not Found" : "200 OK")\r\n"
                + "Content-Length: \(body?.count ?? 0)\r\nConnection: close\r\n\(headers)\r\n"
            let sent = words[0] == "HEAD" ? Data() : body ?? Data()
            connection.send(content: Data(head.utf8) + sent, isComplete: true, completion: .contentProcessed { _ in
                connection.cancel()
            })
        }
    }
    let port = await withCheckedContinuation { continuation in
        listener.stateUpdateHandler = { state in
            if case .ready = state { continuation.resume(returning: listener.port!.rawValue) }
        }
        listener.start(queue: .global())
    }
    return (listener, URL(string: "http://127.0.0.1:\(port)/iso/")!, asked)
}

private func installer(at folder: URL) -> Installer {
    Installer(name: "Test (network install)", system: .linux, folder: folder, pattern: #"test-[0-9.]+\.iso"#,
              sums: .sha256("SHA256SUMS"), size: "tiny")
}

/// A listing with two versions of an image, the checksum of the newer one and the newer one itself.
private func distribution(checksum: String? = nil) throws -> [String: Data] {
    let image = Data(repeating: 3, count: 1 << 16)
    let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try image.write(to: file)
    defer { try? FileManager.default.removeItem(at: file) }
    let sum = try checksum ?? Installer.sha256(of: file)
    return [
        "/iso/": Data(#"<a href="test-1.9.iso">a</a> <a href="test-1.10.iso">b</a> <a href="SHA256SUMS">c</a>"#.utf8),
        "/iso/SHA256SUMS": Data("\(sum)  test-1.10.iso\n".utf8),
        "/iso/test-1.10.iso": image,
    ]
}

/// Archboot's way: links by their whole path, and BLAKE2b checksums a folder above the images.
private func archboot(checksum: String? = nil) throws -> [String: Data] {
    let image = Data(repeating: 5, count: 1 << 16)
    let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try image.write(to: file)
    defer { try? FileManager.default.removeItem(at: file) }
    let sum = try checksum ?? Installer.blake2b(of: file)
    return [
        "/iso/": Data(#"<a href="/iso/test-1.9.iso">a</a> <a href="/iso/test-1.10.iso">b</a>"#.utf8),
        "/b2sum.txt": Data("BLAKE2b (iso/test-1.10.iso) = \(sum)\n".utf8),
        "/iso/test-1.10.iso": image,
    ]
}

private func blake2bInstaller(at folder: URL) -> Installer {
    let list = folder.deletingLastPathComponent().appendingPathComponent("b2sum.txt")
    return Installer(name: "Test (Archboot)", system: .linux, folder: folder, pattern: #"test-[0-9.]+\.iso"#,
                     sums: .blake2b(list), size: "tiny")
}

@MainActor private func settle(_ downloads: Downloads, tries: Int = 500) async throws {
    for _ in 0..<tries where !downloads.active.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
    #expect(downloads.active.isEmpty)
}

@MainActor private func library(_ dir: URL) -> Library {
    setenv("NOTVM_LIBRARY", dir.path, 1)
    let library = Library()
    library.downloads.notices = Notices()
    library.downloads.showInDock = { _ in }
    library.notify = { _, _, _ in }
    return library
}

@Test @MainActor func nothingIsFetchedUntilTheSizeHasBeenOfferedAndAccepted() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let (listener, folder, asked) = try await server(distribution())
    defer { listener.cancel() }
    let library = library(dir)
    var started: [Machine] = []
    library.launch = {
        started.append($1)
        return true
    }
    library.downloads.trusts = { _ in true }
    let test = installer(at: folder)

    // Nothing to accept yet.
    library.downloads.download(test, into: library)
    #expect(library.downloads.active.isEmpty)

    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    guard case .offered(let offer) = library.downloads.states[test.id] else {
        Issue.record("\(String(describing: library.downloads.states[test.id]))")
        return
    }
    #expect(offer.file == "test-1.10.iso")
    #expect(offer.bytes == 1 << 16)
    #expect(!offer.kept)
    #expect(!asked.withLock { $0 }.contains("GET /iso/test-1.10.iso"))
    #expect(library.machines.isEmpty)

    library.downloads.download(test, into: library, name: "Mine", gigabytes: 16)
    try await settle(library.downloads)
    #expect(library.downloads.states[test.id] == nil)
    let machine = try #require(library.machines.last)
    #expect(machine.name == "Mine")
    #expect(machine.installer == library.installers.appendingPathComponent("test-1.10.iso").path)
    #expect(DiskSpace(machine.disk)?.size == 16 << 30)
    #expect(machine.diskBytes == 16 << 30)
    #expect(started.map(\.id) == [machine.id])
}

@Test @MainActor func anImageThatDoesNotMatchItsChecksumIsThrownAway() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let (listener, folder, _) = try await server(distribution(checksum: String(repeating: "0", count: 64)))
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in
        Issue.record("nothing to start")
        return false
    }
    library.downloads.trusts = { _ in true }
    let test = installer(at: folder)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    library.downloads.download(test, into: library)
    try await settle(library.downloads)
    guard case .failed = library.downloads.states[test.id] else {
        Issue.record("accepted")
        return
    }
    #expect(library.machines.isEmpty)
    #expect(try FileManager.default.contentsOfDirectory(atPath: library.installers.path).isEmpty)
}

@Test @MainActor func checksumsAreNotTakenOverAPlainConnectionAndAnOfferCanBeTurnedDown() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let (listener, folder, asked) = try await server(distribution())
    defer { listener.cancel() }
    let library = library(dir)
    let test = installer(at: folder)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    guard case .failed = library.downloads.states[test.id] else {
        Issue.record("trusted http")
        return
    }
    #expect(asked.withLock { $0 }.isEmpty)
    library.downloads.trusts = { _ in true }
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    library.downloads.cancel(test)
    #expect(library.downloads.states[test.id] == nil)
}

@Test(arguments: [true, false]) @MainActor func anImageIsHeldToItsBlake2bChecksum(matches: Bool) async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let files = try archboot(checksum: matches ? nil : String(repeating: "0", count: 128))
    let (listener, folder, asked) = try await server(files)
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in true }
    library.downloads.trusts = { _ in true }
    let test = blake2bInstaller(at: folder)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    library.downloads.download(test, into: library)
    try await settle(library.downloads)
    #expect(asked.withLock { $0 }.contains("GET /b2sum.txt"))
    #expect(library.machines.count == (matches ? 1 : 0))
    let kept = try FileManager.default.contentsOfDirectory(atPath: library.installers.path)
    #expect(kept == (matches ? ["test-1.10.iso"] : []))
}

/// An image already here is checked again before it is used, and one that has changed is fetched anew.
@Test @MainActor func aKeptImageThatNoLongerMatchesIsFetchedAgain() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let files = try archboot()
    let (listener, folder, asked) = try await server(files)
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in true }
    library.downloads.trusts = { _ in true }
    let test = blake2bInstaller(at: folder)
    let kept = library.installers.appendingPathComponent("test-1.10.iso")
    try FileManager.default.createDirectory(at: library.installers, withIntermediateDirectories: true)
    try Data("changed".utf8).write(to: kept)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    library.downloads.download(test, into: library)
    try await settle(library.downloads)
    #expect(asked.withLock { $0 }.contains("GET /iso/test-1.10.iso"))
    #expect(try Data(contentsOf: kept) == files["/iso/test-1.10.iso"])
}

/// macOS has no published checksum, so its size is all there is to tell a whole image from part of one.
@Test @MainActor func aKeptImageWithoutAChecksumIsTakenOnlyWhole() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let image = Data(repeating: 7, count: 1 << 16)
    let (listener, folder, asked) = try await server(["/iso/mac.ipsw": image])
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in true }
    let test = installer(at: folder)
    let kept = library.installers.appendingPathComponent("mac.ipsw")
    try FileManager.default.createDirectory(at: library.installers, withIntermediateDirectories: true)
    try image.prefix(1000).write(to: kept)
    #expect(!Downloads.isKept(kept, bytes: Int64(image.count), checksum: nil), "offered as if it were all here")
    library.downloads.lookUp = { _ in
        Downloads.Offer(file: "mac.ipsw", url: folder.appendingPathComponent("mac.ipsw"), checksum: nil,
                        bytes: Int64(image.count), kept: false)
    }
    for _ in 0..<2 {
        library.downloads.find(test, into: library)
        try await settle(library.downloads)
        library.downloads.download(test, into: library)
        try await settle(library.downloads)
        #expect(try Data(contentsOf: kept) == image)
    }
    // A whole one is not fetched again.
    #expect(asked.withLock { $0 } == ["GET /iso/mac.ipsw"])
    #expect(Downloads.isKept(kept, bytes: Int64(image.count), checksum: nil))
    #expect(Downloads.isKept(kept, bytes: nil, checksum: nil), "a size that is not known holds nothing up")
}

/// What came is not of the size that was offered: nothing is made of it.
@Test @MainActor func aDownloadWithoutAChecksumIsHeldToItsSize() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let (listener, folder, _) = try await server(["/iso/mac.ipsw": Data("Sign in to this network".utf8)])
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in true }
    let test = installer(at: folder)
    library.downloads.lookUp = { _ in
        Downloads.Offer(file: "mac.ipsw", url: folder.appendingPathComponent("mac.ipsw"), checksum: nil,
                        bytes: 1 << 16, kept: false)
    }
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    library.downloads.download(test, into: library)
    try await settle(library.downloads)
    #expect(library.downloads.states[test.id] == .failed(Downloads.Failure.corrupt.localizedDescription))
    #expect(library.machines.isEmpty)
    #expect(!FileManager.default.fileExists(atPath: library.installers.appendingPathComponent("mac.ipsw").path))
}

/// An installer that says it has checksums is not offered when its image is not in the list.
@Test @MainActor func anImageMissingFromTheListOfChecksumsIsNotOffered() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    var files = try archboot()
    files["/b2sum.txt"] = Data("BLAKE2b (iso/other.iso) = \(String(repeating: "0", count: 128))\n".utf8)
    let (listener, folder, _) = try await server(files)
    defer { listener.cancel() }
    let library = library(dir)
    library.downloads.trusts = { _ in true }
    let test = blake2bInstaller(at: folder)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    #expect(library.downloads.states[test.id]
        == .failed(Downloads.Failure.notListed.localizedDescription))
}

@Test func everyInstallerIsFetchedSecurelyAndHasAChecksum() {
    #expect(Installer.all.allSatisfy { $0.folder.scheme == "https" && $0.sums != nil })
    for case .blake2b(let list) in Installer.all.map(\.sums) { #expect(list.scheme == "https") }
    let alpine = Installer.all.first { $0.name.hasPrefix("Alpine") }!
    let listing = #"<a href="alpine-standard-3.25.0-aarch64.iso">a</a> <a href="alpine-standard-3.25.0-aarch64.iso.sha256">b</a> <a href="alpine-virt-3.25.0-aarch64.iso">c</a> <a href="alpine-standard-3.26.0_rc1-aarch64.iso">d</a>"#
    #expect(Installer.newest(in: listing, matching: alpine.pattern) == "alpine-standard-3.25.0-aarch64.iso")
    guard case .sha256(let sums) = alpine.sums else {
        Issue.record("Alpine's checksums are SHA-256")
        return
    }
    #expect(Installer.newest(in: listing, matching: sums) == "alpine-standard-3.25.0-aarch64.iso.sha256")
}

@Test func aListOfChecksumsIsOnlyBelievedFromTheHostItWasAskedOf() {
    let asked = URL(string: "https://cdimage.debian.org/debian-cd/SHA256SUMS")
    #expect(Installer.answeredBy(asked, URL(string: "https://cdimage.debian.org/debian-cd/current/SHA256SUMS")))
    #expect(Installer.answeredBy(asked, URL(string: "https://CDIMAGE.debian.org/x")))
    #expect(!Installer.answeredBy(asked, URL(string: "https://mirror.example.net/debian-cd/SHA256SUMS")))
    #expect(!Installer.answeredBy(asked, nil))
}

@Test func freeBSDIsOnlyOfferedWhereTheAnnouncementOnAnotherHostAgrees() {
    let freebsd = Installer.all.first { $0.shortName == "FreeBSD" }
    #expect(freebsd?.confirmedBy?.host() == "www.freebsd.org")
    #expect(freebsd?.folder.host() == "download.freebsd.org")
    // The announcement prints lines like this one, among others of other hashes and images.
    let page = """
        <pre>  SHA512 (FreeBSD-15.2-RELEASE-arm64-aarch64-bootonly.iso) = \(String(repeating: "a", count: 128))
          SHA256 (FreeBSD-15.2-RELEASE-arm64-aarch64-bootonly.iso) = \(String(repeating: "b", count: 64))
          SHA256 (FreeBSD-15.2-RELEASE-amd64-bootonly.iso) = \(String(repeating: "c", count: 64))
        """
    let name = "FreeBSD-15.2-RELEASE-arm64-aarch64-bootonly.iso"
    #expect(Installer.checksum(of: name, in: page) == String(repeating: "b", count: 64))
    #expect(Installer.checksum(of: "FreeBSD-15.2-RELEASE-arm64-aarch64-other.iso", in: page) == nil)
}

@Test @MainActor func anImageIsNotOfferedWhenTheSecondListDisagreesOrLeavesItOut() async throws {
    for page in ["\(String(repeating: "0", count: 64))  test-1.10.iso\n", "nothing here\n"] {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: dir) }
        var files = try distribution()
        files["/announce"] = Data(page.utf8)
        let (listener, folder, _) = try await server(files)
        defer { listener.cancel() }
        let library = library(dir)
        library.downloads.trusts = { _ in true }
        var test = installer(at: folder)
        test.confirmedBy = folder.deletingLastPathComponent().appendingPathComponent("announce")
        library.downloads.find(test, into: library)
        try await settle(library.downloads)
        guard case .failed = library.downloads.states[test.id] else {
            Issue.record("offered although the lists disagree")
            return
        }
    }
}

@Test func aKeptDownloadIsDeletedFromTheInstallersFolderAndNothingElse() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("kept-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let other = folder.appendingPathComponent("other.iso")
    try Data(count: 4096).write(to: other)
    try Data(count: 8192).write(to: folder.appendingPathComponent("test-1.10.iso"))
    let offer = Downloads.Offer(
        file: "test-1.10.iso", url: URL(string: "https://example.org/test-1.10.iso")!, checksum: nil, bytes: 8192,
        kept: true)
    #expect((Downloads.keptBytes(offer, in: folder) ?? 0) >= 8192)
    try Downloads.removeKept(offer, in: folder)
    #expect(!FileManager.default.fileExists(atPath: Downloads.keptFile(offer, in: folder).path))
    #expect(FileManager.default.fileExists(atPath: other.path))
    #expect(Downloads.keptBytes(offer, in: folder) == nil)
    // Already gone is not a failure.
    try Downloads.removeKept(offer, in: folder)
}

@Test func theInstallerListIsNarrowedByTheWordsOfAQuery() {
    let all = Installer.all + [Installer.macos]
    #expect(Installer.matching("", in: all) == all)
    #expect(Installer.matching("  ", in: all) == all)
    #expect(Installer.matching("debian", in: all).map(\.shortName) == ["Debian"])
    #expect(Installer.matching("BSD net", in: all).map(\.shortName) == ["FreeBSD", "OpenBSD"])
    #expect(Installer.matching("nothing like it", in: all).isEmpty)
}

@Test func resettingTheSettingsClearsTheChoicesAndNothingElse() throws {
    let defaults = MemoryDefaults()
    for key in Settings.resettable { defaults.set("chosen", forKey: key) }
    for key in [Settings.page, Settings.pane, Settings.onboarded, "lastUpdateCheck", "unrelated"] {
        defaults.set("kept", forKey: key)
    }
    Settings.reset(in: defaults)
    for key in Settings.resettable { #expect(defaults.object(forKey: key) == nil, "\(key)") }
    for key in [Settings.page, Settings.pane, Settings.onboarded, "lastUpdateCheck", "unrelated"] {
        #expect(defaults.string(forKey: key) == "kept", "\(key)")
    }
    #expect(Set(Settings.resettable).count == Settings.resettable.count)
}

@MainActor @Test func theMacStaysAwakeOnlyWhileAnImageComesIn() {
    let downloads = Downloads()
    let (debian, ubuntu) = (Installer.all[0], Installer.all[1])
    for waiting: Downloads.State in [.finding, .failed("no")] {
        downloads.pose(debian, waiting)
        #expect(downloads.awake == nil)
    }
    downloads.pose(debian, .fetching(DownloadProgress(done: 1, total: 2)))
    #expect(downloads.awake != nil)
    downloads.pose(ubuntu, .checking)
    downloads.pose(debian, nil)
    #expect(downloads.awake != nil)
    downloads.pose(ubuntu, nil)
    #expect(downloads.awake == nil)
}

@Test func aDownloadSaysHowMuchHasComeAndHowLongTheRestTakes() {
    var progress = DownloadProgress(done: 1_200_000_000, total: 4_000_000_000)
    #expect(progress.words == "1.2 of 4 GB")
    progress.secondsLeft = 6 * 60 + 10
    #expect(progress.words == "1.2 of 4 GB, about 6 minutes left")
    progress.secondsLeft = 59
    #expect(progress.words == "1.2 of 4 GB, less than a minute left")
    progress.secondsLeft = 80
    #expect(progress.words == "1.2 of 4 GB, about 1 minute left")
    progress.secondsLeft = 3 * 3600
    #expect(progress.words == "1.2 of 4 GB, about 3 hours left")
    #expect(DownloadProgress(done: 0, total: 700_000_000).words == "0 of 700 MB")
    // With no total there are only the bytes that came.
    #expect(DownloadProgress(done: 5_000_000, total: nil).words == "5 MB")
    #expect(DownloadProgress(done: 5_000_000, total: nil).fraction == nil)
}

@Test func theTimeLeftIsSaidOnlyAfterFiveSecondsAndFollowsTheSpeed() throws {
    var rate = TransferRate()
    let start = ContinuousClock.now
    var left: Double?
    for second in 0...4 {
        left = rate.secondsLeft(done: Int64(second) * 10, total: 1000, at: start + .seconds(second))
        #expect(left == nil, "said after \(second) seconds")
    }
    left = rate.secondsLeft(done: 50, total: 1000, at: start + .seconds(5))
    #expect(abs(try #require(left) - 95) < 1)
    // Twice as fast from here: the figure comes down, but not all at once.
    left = rate.secondsLeft(done: 70, total: 1000, at: start + .seconds(6))
    let after = try #require(left)
    #expect(after < 93 && after > 46.5)
    // Without a total there is no time to give.
    #expect(rate.secondsLeft(done: 90, total: nil, at: start + .seconds(7)) == nil)
}

@Test func aDownloadNeedsItsSizeAndTwoGigabytesToSpare() {
    let gigabyte: Int64 = 1_000_000_000
    let (bytes, spare) = (4 * gigabyte, DownloadRoom.spare)
    func short(_ bytes: Int64?, kept: Bool = false, macos: Bool = false, free: Int64?) -> Int64? {
        DownloadRoom.shortfall(bytes: bytes, kept: kept, macos: macos, free: free)
    }
    #expect(short(bytes, free: bytes + spare) == nil)
    #expect(short(bytes, free: bytes + spare - 1) == 1)
    // macOS takes as much again once installed.
    #expect(short(bytes, macos: true, free: 2 * bytes + spare) == nil)
    #expect(short(bytes, macos: true, free: bytes + spare) == bytes)
    // Nothing is held up by what is not known, or by an image that is here already.
    #expect(short(nil, free: 0) == nil)
    #expect(short(bytes, free: nil) == nil)
    #expect(short(bytes, kept: true, free: 0) == nil)
    // A server may say any size at all.
    #expect(short(.max, free: 0) == .max)
    #expect(short(.max, macos: true, free: gigabyte) == .max - gigabyte)
    #expect(DownloadRoom.words(free: 42 * gigabyte, shortfall: nil) == "42 GB free on this Mac")
    #expect(DownloadRoom.words(free: gigabyte, shortfall: 2 * gigabyte + 1)
        == "1 GB free on this Mac. Not enough room. Free up about 3 GB.")
}

@Test @MainActor func aDownloadThatDoesNotFitIsNotBegun() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let (listener, folder, asked) = try await server(distribution())
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in true }
    library.downloads.trusts = { _ in true }
    var free: Int64 = 1000
    library.downloads.freeBytes = { _ in free }
    let test = installer(at: folder)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    #expect(library.downloads.macFree == 1000)
    library.downloads.download(test, into: library)
    #expect(library.downloads.active.isEmpty)
    #expect(!asked.withLock { $0 }.contains("GET /iso/test-1.10.iso"))
    // Room made since is seen when the button is pressed.
    free = 1 << 40
    library.downloads.download(test, into: library)
    try await settle(library.downloads)
    #expect(library.machines.count == 1)
}

@MainActor @Test func severalDownloadsAreOneFigureThatMovesByWholePercents() {
    let downloads = Downloads()
    var dock: [Double?] = []
    downloads.showInDock = { dock.append($0) }
    let (debian, ubuntu) = (Installer.all[0], Installer.all[1])
    downloads.pose(debian, .fetching(DownloadProgress(done: 100, total: 1000)))
    #expect(downloads.overall == Downloads.Overall(names: ["Debian"], percent: 10, checking: false))
    #expect(downloads.overall?.words == "Downloading Debian, 10 percent")
    downloads.pose(debian, .fetching(DownloadProgress(done: 109, total: 1000)))
    #expect(dock == [0.1], "told of less than a whole percent")
    downloads.pose(ubuntu, .fetching(DownloadProgress(done: 2900, total: 3000)))
    #expect(downloads.overall?.percent == 75)
    #expect(downloads.overall?.words == "Downloading 2 installers, 75 percent")
    #expect(downloads.cards.map(\.id) == [debian.id, ubuntu.id])
    // Sizes that no server means are still added up.
    downloads.pose(debian, .fetching(DownloadProgress(done: 109, total: .max)))
    #expect(downloads.overall?.percent == 0)
    downloads.pose(debian, .fetching(DownloadProgress(done: 109, total: 1000)))
    // What is checked has come in whole.
    downloads.pose(ubuntu, .checking)
    #expect(downloads.overall?.percent == 77)
    downloads.pose(debian, nil)
    #expect(downloads.overall?.words == "Checking Ubuntu Server 24.04 LTS")
    downloads.pose(ubuntu, nil)
    #expect(downloads.overall == nil && downloads.cards.isEmpty)
    #expect(dock.last == .some(nil))
    // A look up is no download, and neither is its failure.
    downloads.pose(debian, .finding)
    downloads.pose(ubuntu, .failed("no"))
    #expect(downloads.cards.isEmpty && downloads.overall == nil)
    downloads.pose(ubuntu, .failed("no"), begun: true)
    #expect(downloads.cards.map(\.id) == [ubuntu.id])
    downloads.cancel(ubuntu)
    #expect(downloads.cards.isEmpty)
}

@Test @MainActor func aDownloadThatFailedKeepsItsCardAndCanBeTriedAgain() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    var files = try distribution()
    let image = files.removeValue(forKey: "/iso/test-1.10.iso")!
    // The image can be asked about but not fetched, until the server is put right.
    let served = OSAllocatedUnfairLock(initialState: files)
    let (listener, folder, _) = try await server { served.withLock { $0 } }
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in true }
    library.downloads.trusts = { _ in true }
    library.downloads.showInDock = { _ in }
    let test = installer(at: folder)
    served.withLock { $0["/iso/test-1.10.iso"] = image }
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    served.withLock { $0["/iso/test-1.10.iso"] = nil }
    library.downloads.download(test, into: library, name: "Kept Name", gigabytes: 16)
    try await settle(library.downloads)
    let card = try #require(library.downloads.cards.first)
    guard case .failed = card.state else {
        Issue.record("\(card.state)")
        return
    }
    served.withLock { $0["/iso/test-1.10.iso"] = image }
    library.downloads.retry(test, into: library)
    try await settle(library.downloads)
    #expect(library.machines.map(\.name) == ["Kept Name"])
    #expect(library.downloads.cards.isEmpty)
}

@Test @MainActor func aDownloadedInstallerCanBeGivenAnEncryptedDisk() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let (listener, folder, _) = try await server(distribution())
    defer { listener.cancel() }
    let library = library(dir)
    library.downloads.trusts = { _ in true }
    library.downloads.showInDock = { _ in }
    let tool = dir.appendingPathComponent("notvm")
    try "#!/bin/sh\necho \"$@\" > \"\(dir.path)/args\"\ncat > \"\(dir.path)/input\"\n: > \"$4\"\n"
        .write(to: tool, atomically: true, encoding: .utf8)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: tool.path)
    library.binaryOverride = tool
    library.diskSecrets = DiskSecrets(
        saved: { _ in nil }, save: { _, _ in Issue.record("kept unasked"); return false },
        ask: { _ in Issue.record("asked again"); return nil }, askChange: { _, _ in nil })
    var given: String?
    library.launch = { library, machine in
        given = library.diskPassword(for: machine, unattended: false)
        return true
    }
    let test = installer(at: folder)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    library.downloads.download(test, into: library, lock: DiskLock(password: "a password", remember: false))
    // A program makes the disk, which takes seconds to start and end while the whole suite runs.
    try await settle(library.downloads, tries: 6000)
    let machine = try #require(library.machines.first)
    #expect(machine.disk.hasSuffix(".nenc") && machine.installer != nil)
    let args = try String(contentsOf: dir.appendingPathComponent("args"), encoding: .utf8)
    #expect(args.hasPrefix("img create --encrypt \(machine.disk) ") && !args.contains("a password"))
    #expect(try String(contentsOf: dir.appendingPathComponent("input"), encoding: .utf8) == "a password\n")
    #expect(given == "a password" && library.passwordInHand.isEmpty)
}

@Test(arguments: [true, false]) @MainActor func aDownloadSaysThatItEnded(away: Bool) async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    var files = try distribution()
    let image = files.removeValue(forKey: "/iso/test-1.10.iso")!
    let served = OSAllocatedUnfairLock(initialState: files.merging(["/iso/test-1.10.iso": image]) { $1 })
    let (listener, folder, _) = try await server { served.withLock { $0 } }
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in true }
    library.downloads.trusts = { _ in true }
    library.appIsInFront = { !away }
    var told: [String] = []
    library.notify = { title, body, _ in told.append("\(title): \(body)") }
    let notices = library.downloads.notices
    let test = installer(at: folder)

    // Cancelling says nothing, and neither does a look up that fails.
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    library.downloads.cancel(test)
    served.withLock { $0 = [:] }
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    #expect(notices.items.isEmpty && told.isEmpty)

    served.withLock { $0 = files.merging(["/iso/test-1.10.iso": image]) { $1 } }
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    served.withLock { $0["/iso/test-1.10.iso"] = nil }
    library.page = .overview
    library.downloads.download(test, into: library)
    try await settle(library.downloads)
    #expect(notices.items.map(\.text) == ["Could not download Test"])
    #expect(told.count == (away ? 1 : 0))
    notices.perform(try #require(notices.items.first))
    #expect(library.page == .installers)

    served.withLock { $0["/iso/test-1.10.iso"] = image }
    library.page = .overview
    library.downloads.retry(test, into: library)
    try await settle(library.downloads)
    let machine = try #require(library.machines.first)
    // All Machines goes to the new machine, as Get an Installer does.
    #expect(library.page == .machine(machine.id))
    #expect(notices.items.map(\.text) == ["“Test” is ready. Its installer is starting."])
    #expect(told.count == (away ? 2 : 0))
    #expect(!away || told.last == "Test: It is ready. Its installer is starting.")
}

@Test @MainActor func cancellingWhileAKeptImageIsCheckedMakesNoMachine() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let library = library(dir)
    library.launch = { _, _ in true }
    try FileManager.default.createDirectory(at: library.installers, withIntermediateDirectories: true)
    try Data("kept".utf8).write(to: library.installers.appendingPathComponent("kept.iso"))
    let debian = Installer.all[0]
    library.downloads.lookUp = { _ in
        Downloads.Offer(file: "kept.iso", url: debian.folder, checksum: nil, bytes: 4, kept: true)
    }
    library.downloads.find(debian, into: library)
    try await settle(library.downloads)
    library.downloads.download(debian, into: library)
    #expect(library.downloads.states[debian.id] == .checking)
    library.downloads.cancel(debian)
    // At once, not when the check is done.
    #expect(library.downloads.states[debian.id] == nil && library.downloads.cards.isEmpty)
    for _ in 0..<100 { await Task.yield() }
    try await Task.sleep(for: .milliseconds(200))
    #expect(library.machines.isEmpty)
    #expect(library.downloads.states[debian.id] == nil)
}

@Test @MainActor func aLookUpCalledOffCanBeAskedAgainBeforeItHasEnded() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let library = library(dir)
    let macos = Installer.macos
    let offer = Downloads.Offer(file: "mac.ipsw", url: macos.folder, checksum: nil, bytes: 4, kept: false)
    // Like asking Apple, which goes on whether or not anyone still wants the answer.
    var waiting: [CheckedContinuation<Downloads.Offer, Never>] = []
    library.downloads.lookUp = { _ in await withCheckedContinuation { waiting.append($0) } }
    func asked(_ count: Int) async throws {
        for _ in 0..<500 where waiting.count < count { try await Task.sleep(for: .milliseconds(10)) }
        try #require(waiting.count == count)
    }
    library.downloads.find(macos, into: library)
    try await asked(1)
    library.downloads.cancel(macos)
    #expect(library.downloads.states[macos.id] == nil)
    library.downloads.find(macos, into: library)
    try await asked(2)
    // The first answer, late, changes nothing.
    waiting[0].resume(returning: offer)
    try await Task.sleep(for: .milliseconds(100))
    #expect(library.downloads.states[macos.id] == .finding)
    #expect(library.downloads.active == [macos.id])
    waiting[1].resume(returning: offer)
    try await settle(library.downloads)
    #expect(library.downloads.states[macos.id] == .offered(offer))
}

@Test @MainActor func aDownloadWhoseDiskCannotFitTheDriveIsNotBegun() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let (listener, folder, asked) = try await server(distribution())
    defer { listener.cancel() }
    let library = library(dir)
    library.launch = { _, _ in true }
    library.downloads.trusts = { _ in true }
    library.volumeHolding = { _ in DiskVolume(name: "Stick", format: "ExFAT", sparse: false, free: 40 << 30) }
    let test = installer(at: folder)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)
    #expect(!library.downloads.download(test, into: library, gigabytes: 64))
    #expect(library.problem?.contains("Stick") == true)
    #expect(!asked.withLock { $0 }.contains("GET /iso/test-1.10.iso"))
    #expect(library.machines.isEmpty)
}

@Test @MainActor func aListThatHasChangedOnTheServerIsFetchedAgain() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let before = try distribution(checksum: String(repeating: "0", count: 64))
    let served = OSAllocatedUnfairLock(initialState: before)
    // As Debian and Ubuntu answer: when it was last changed, and nothing about how long it may be kept.
    let (listener, folder, _) = try await server(headers: "Last-Modified: Sat, 01 Aug 2026 00:00:00 GMT\r\n") {
        served.withLock { $0 }
    }
    defer { listener.cancel() }
    let library = library(dir)
    library.downloads.trusts = { _ in true }
    let test = installer(at: folder)
    func offered() async throws -> Installer.Checksum? {
        library.downloads.find(test, into: library)
        try await settle(library.downloads)
        guard case .offered(let offer) = library.downloads.states[test.id] else { return nil }
        library.downloads.cancel(test)
        return offer.checksum
    }
    #expect(try await offered() == .sha256(String(repeating: "0", count: 64)))
    let after = try distribution()
    served.withLock { $0 = after }
    let sum = Installer.checksum(of: "test-1.10.iso", in: String(decoding: after["/iso/SHA256SUMS"]!, as: UTF8.self))
    #expect(try await offered() == .sha256(try #require(sum)))
}

@Test @MainActor func aSignedListIsTakenOnlyWithTheRightSignature() async throws {
    let distributor = Curve25519.Signing.PrivateKey()
    let number = Data("Ed".utf8) + Data(repeating: 1, count: 8)
    let key = (number + distributor.publicKey.rawRepresentation).base64EncodedString()
    let other = Curve25519.Signing.PrivateKey()
    // Signed right, by another key, and signed right but not the list of this folder.
    for (signer, holding, taken) in [(distributor, "test-1.10.iso", true), (other, "test-1.10.iso", false),
                                     (distributor, "INSTALL.arm64", false)] {
        var files = try distribution()
        let list = try #require(files["/iso/SHA256SUMS"])
        let signature = (number + (try signer.signature(for: list))).base64EncodedString()
        files["/iso/SHA256SUMS.sig"] = Data("untrusted comment: test\n\(signature)\n".utf8) + list
        let (listener, folder, asked) = try await server(files)
        defer { listener.cancel() }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: dir) }
        let library = library(dir)
        library.downloads.trusts = { _ in true }
        library.downloads.signedBy = { _ in .signify(file: "SHA256SUMS.sig", key: key, holding: holding) }
        let test = installer(at: folder)
        library.downloads.find(test, into: library)
        try await settle(library.downloads)

        if taken {
            guard case .offered = library.downloads.states[test.id] else {
                Issue.record("not offered: \(String(describing: library.downloads.states[test.id]))")
                continue
            }
        } else {
            #expect(library.downloads.states[test.id]
                == .failed(Downloads.Failure.unsigned(test.shortName).localizedDescription))
            #expect(!asked.withLock { $0 }.contains { $0.hasSuffix("test-1.10.iso") })
        }
    }
}

@Test(arguments: ["detached", "clearsigned elsewhere", "signify"]) @MainActor
func aListWhoseSignatureIsNotThereIsSaidToLackIt(how: String) async throws {
    let signer = try Signer()
    let (listener, folder, asked) = try await server(distribution())
    defer { listener.cancel() }
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let library = library(dir)
    library.downloads.trusts = { _ in true }
    let rule: Signatures.Rule = switch how {
    case "detached": .detached(suffix: ".sign", key: signer.key)
    case "signify": .signify(file: "SHA256SUMS.sig", key: "", holding: "test-1.10.iso")
    default: .clearsignedAt(folder.appendingPathComponent("CHECKSUM.asc"), key: signer.key)
    }
    library.downloads.signedBy = { _ in rule }
    let test = installer(at: folder)
    library.downloads.find(test, into: library)
    try await settle(library.downloads)

    #expect(library.downloads.states[test.id]
        == .failed(Downloads.Failure.unsignedList(test.shortName).localizedDescription))
    #expect(!asked.withLock { $0 }.contains { $0.hasSuffix("test-1.10.iso") })
}

@Test @MainActor func cancellingTheCheckOfAKeptImageLeavesItsFile() async throws {
    let signer = try Signer()
    var files = try distribution()
    let image = try #require(files["/iso/test-1.10.iso"])
    // Another key's signature: a check that is let finish would delete the file.
    files["/iso/test-1.10.iso.asc"] = try Signer().signature(over: image)
    let (listener, folder, _) = try await server(files)
    defer { listener.cancel() }
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let library = library(dir)
    library.downloads.trusts = { _ in true }
    library.downloads.signedBy = { _ in .image(suffix: ".asc", key: signer.key) }
    let kept = library.installers.appendingPathComponent("test-1.10.iso")
    try FileManager.default.createDirectory(at: library.installers, withIntermediateDirectories: true)
    try image.write(to: kept)
    let wanted = installer(at: folder)
    library.downloads.find(wanted, into: library)
    try await settle(library.downloads)

    #expect(library.downloads.download(wanted, into: library))
    #expect(library.downloads.states[wanted.id] == .checking)
    library.downloads.cancel(wanted)
    // The check goes on unwatched; long enough for it to end.
    try await Task.sleep(for: .seconds(1))
    #expect(FileManager.default.fileExists(atPath: kept.path))
    #expect(library.downloads.states[wanted.id] == nil)
}

/// An image signed by its makers: offered only with its signature, taken only if that is right, whether it has just
/// come or was kept.
@Test(arguments: ["right", "another key", "no signature", "kept and changed"]) @MainActor
func aSignedImageIsTakenOnlyWithTheRightSignature(how: String) async throws {
    let signer = try Signer()
    var files = try distribution()
    let image = try #require(files["/iso/test-1.10.iso"])
    if how != "no signature" {
        files["/iso/test-1.10.iso.asc"] = try (how == "another key" ? Signer() : signer).signature(over: image)
    }
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let library = library(dir)
    library.downloads.trusts = { _ in true }
    library.downloads.signedBy = { _ in .image(suffix: ".asc", key: signer.key) }
    let kept = library.installers.appendingPathComponent("test-1.10.iso")
    if how == "kept and changed" {
        // Kept, with a list that agrees with it and not with the signature: what a taken-over server could serve.
        let other = Data("another image".utf8)
        try FileManager.default.createDirectory(at: library.installers, withIntermediateDirectories: true)
        try other.write(to: kept)
        let hash = SHA256.hash(data: other).map { String(format: "%02x", $0) }.joined()
        files["/iso/SHA256SUMS"] = Data("\(hash)  test-1.10.iso\n".utf8)
    }
    // Where the list agrees with the image, it is the signature alone that says no.
    let (listener, folder, asked) = try await server(files)
    defer { listener.cancel() }
    let wanted = installer(at: folder)
    library.downloads.find(wanted, into: library)
    try await settle(library.downloads)

    if how == "no signature" {
        #expect(library.downloads.states[wanted.id]
            == .failed(Downloads.Failure.unsignedImage(wanted.shortName).localizedDescription))
        #expect(!asked.withLock { $0 }.contains { $0.hasSuffix("test-1.10.iso") })
        return
    }
    #expect(library.downloads.download(wanted, into: library))
    try await settle(library.downloads)
    if how == "right" {
        #expect(library.downloads.states[wanted.id] == nil)
        #expect(try Data(contentsOf: kept) == image)
    } else {
        #expect(library.downloads.states[wanted.id]
            == .failed(Downloads.Failure.badImage(wanted.shortName).localizedDescription))
        #expect(!FileManager.default.fileExists(atPath: kept.path))
        #expect(library.machines.isEmpty)
    }
}
