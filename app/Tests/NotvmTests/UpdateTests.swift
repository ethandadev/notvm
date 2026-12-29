import AppKit
import Darwin
import Foundation
import Network
import SwiftUI
import Testing
import os

@testable import Notvm

// The updater. Nothing here reaches the network, the installed app or the Trash, and only throwaway copies, in folders
// under NOTVM_TEST_SCRATCH when it is set, are ever replaced.

/// A folder of its own, to be removed by whoever asked for it.
private func scratch(_ name: String = "update") throws -> URL {
    let base = ProcessInfo.processInfo.environment["NOTVM_TEST_SCRATCH"].map { URL(fileURLWithPath: $0) }
        ?? FileManager.default.temporaryDirectory
    let folder = base.appendingPathComponent("\(name)-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    return folder
}

private func exists(_ url: URL) -> Bool { FileManager.default.fileExists(atPath: url.path) }

private func version(_ text: String) -> AppVersion { AppVersion(text)! }

// MARK: - Versions

@Test func versionsCompareAsNumbers() {
    #expect(version("0.5.0") < version("0.5.1"))
    #expect(version("0.9.1") < version("0.10.0"))
    #expect(version("0.99.99") < version("1.0"))
    #expect(version("v0.5.0") == version("0.5"))
    #expect(version("1.0.0") == version("1"))
    #expect(!(version("0.5.0") < version("0.5")))
    #expect(!(version("0.5") < version("0.5.0")))
    #expect(version("v0.6.0").description == "0.6.0")
    #expect(AppVersion(OperatingSystemVersion(majorVersion: 26, minorVersion: 0, patchVersion: 0)) == version("26.0"))
    #expect(AppVersion(OperatingSystemVersion(majorVersion: 26, minorVersion: 1, patchVersion: 2)).description == "26.1.2")
}

@Test(arguments: ["", "v", "0.5-beta", "0.5.0-rc.1", "1..0", "a.b", "1.", ".1", "-1.0", "1.2.3.4.5.6.7",
                  "12345678901.0", "nightly", "0.5.0 ", "１.0"])
func wordsAreNotVersions(_ text: String) {
    #expect(AppVersion(text) == nil)
}

// MARK: - Releases

private func answer(
    tag: String = "v0.6.0", draft: Bool = false, prerelease: Bool = false, asset: String = "notvm-0.6.0.dmg",
    address: String? = nil, size: Int = 14_000_000, state: String = "uploaded", digest: String? = nil,
    page: String = "https://github.com/ethandadev/notvm/releases/tag/v0.6.0", body: String = "Fixed."
) -> Data {
    let address = address ?? "https://github.com/ethandadev/notvm/releases/download/\(tag)/\(asset)"
    var file: [String: Any] = ["name": asset, "size": size, "state": state, "browser_download_url": address]
    if let digest { file["digest"] = digest }
    let release: [String: Any] = [
        "tag_name": tag, "name": "notvm", "draft": draft, "prerelease": prerelease, "body": body, "html_url": page,
        "published_at": "2026-12-13T11:49:32Z",
        "assets": [["name": "notvm-film.mp4", "size": 5, "state": "uploaded",
                    "browser_download_url": "https://github.com/ethandadev/notvm/releases/download/\(tag)/notvm-film.mp4"],
                   file],
    ]
    return try! JSONSerialization.data(withJSONObject: release)
}

@Test func aReleaseIsReadFromGitHubsAnswer() throws {
    let hex = String(repeating: "AB12", count: 16)
    let release = try #require(try Release.read(answer(digest: "sha256:\(hex)", body: "## New\n- One")))
    #expect(release.version == version("0.6.0"))
    #expect(release.image.absoluteString
        == "https://github.com/ethandadev/notvm/releases/download/v0.6.0/notvm-0.6.0.dmg")
    #expect(release.size == 14_000_000)
    #expect(release.sha256 == hex.lowercased())
    #expect(release.notes == "## New\n- One")
    #expect(release.page.absoluteString == "https://github.com/ethandadev/notvm/releases/tag/v0.6.0")
    #expect(release.published == Date(timeIntervalSince1970: 1_797_162_572))
}

@Test func draftsAndPrereleasesAreNeverOffered() throws {
    #expect(try Release.read(answer(draft: true)) == nil)
    #expect(try Release.read(answer(prerelease: true)) == nil)
}

@Test func aDigestOfAnotherKindIsNotUsed() throws {
    #expect(try Release.read(answer(digest: "md5:abc"))?.sha256 == nil)
    #expect(try Release.read(answer(digest: "sha256:abc"))?.sha256 == nil)
    #expect(try Release.read(answer())?.sha256 == nil)
}

@Test func aPageElsewhereIsNotOpened() throws {
    let release = try #require(try Release.read(answer(page: "https://example.com/notvm")))
    #expect(release.page == UpdateAddresses.releases)
}

@Test func anAnswerThatCannotBeUsedSaysSo() {
    #expect(throws: UpdateError.noImage) { try Release.read(answer(asset: "notvm-0.7.0.dmg")) }
    #expect(throws: UpdateError.noImage) { try Release.read(answer(state: "open")) }
    #expect(throws: UpdateError.badAnswer) { try Release.read(answer(tag: "nightly")) }
    #expect(throws: UpdateError.badAnswer) { try Release.read(answer(address: "https://example.com/notvm-0.6.0.dmg")) }
    #expect(throws: UpdateError.badAnswer) {
        try Release.read(answer(address: "http://github.com/ethandadev/notvm/releases/download/v0.6.0/notvm-0.6.0.dmg"))
    }
    #expect(throws: UpdateError.badAnswer) {
        try Release.read(answer(address: "https://github.com/someone/notvm/releases/download/v0.6.0/notvm-0.6.0.dmg"))
    }
    #expect(throws: UpdateError.badAnswer) { try Release.read(answer(size: 0)) }
    #expect(throws: UpdateError.badAnswer) { try Release.read(answer(size: 2 << 30)) }
    #expect(throws: UpdateError.badAnswer) { try Release.read(Data("<html>".utf8)) }
    #expect(throws: UpdateError.badAnswer) { try Release.read(Data("{}".utf8)) }
}

// MARK: - Addresses

@Test(arguments: [
    "https://github.com/ethandadev/notvm/releases/download/v1/notvm-1.dmg",
    "https://objects.githubusercontent.com/github-production-release-asset/1?sig=x",
    "https://release-assets.githubusercontent.com/github-production-release-asset/1?sp=r",
    "https://githubusercontent.com/a",
    "https://GitHub.com/a",
    "https://github.com:443/a",
])
func downloadsComeFromGitHub(_ address: String) {
    #expect(UpdateAddresses.mayDownload(URL(string: address)!))
}

@Test(arguments: [
    "http://github.com/a",
    "https://example.com/a",
    "https://github.com.example.com/a",
    "https://evilgithubusercontent.com/a",
    "https://githubusercontent.com.example.com/a",
    "https://someone@github.com/a",
    "https://someone:secret@github.com/a",
    "https://github.com:8443/a",
    "https://github.com/a/../b",
    "file:///tmp/a.dmg",
    "ftp://github.com/a",
    "https:///a",
])
func downloadsComeFromNowhereElse(_ address: String) {
    #expect(!UpdateAddresses.mayDownload(URL(string: address)!))
}

@Test func theCheckAsksOnlyGitHubsInterface() {
    #expect(UpdateAddresses.latest.absoluteString == "https://api.github.com/repos/ethandadev/notvm/releases/latest")
    #expect(UpdateAddresses.mayAsk(UpdateAddresses.latest))
    #expect(!UpdateAddresses.mayAsk(URL(string: "https://github.com/ethandadev/notvm")!))
    #expect(!UpdateAddresses.mayAsk(URL(string: "http://api.github.com/a")!))
    #expect(UpdateAddresses.isPage(UpdateAddresses.releases))
    #expect(!UpdateAddresses.isAsset(UpdateAddresses.releases))
    #expect(!UpdateAddresses.isPage(URL(string: "https://github.com/ethandadev/other/releases/tag/v1")!))
}

@Test func aCheckSaysNothingAboutThisMac() async throws {
    // What goes over the wire, caught by a server on this Mac.
    let local = NWParameters.tcp
    local.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
    let listener = try NWListener(using: local)
    let heard = OSAllocatedUnfairLock(initialState: "")
    listener.newConnectionHandler = { connection in
        connection.start(queue: .global())
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, _, _ in
            heard.withLock { $0 = String(decoding: data ?? Data(), as: UTF8.self) }
            let reply = "HTTP/1.1 200 OK\r\nSet-Cookie: a=b\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}"
            connection.send(content: Data(reply.utf8), isComplete: true, completion: .contentProcessed { _ in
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

    let session = URLSession(configuration: .anonymous)
    defer { session.finishTasksAndInvalidate() }
    var request = ReleaseFeed.request
    #expect(request.url == UpdateAddresses.latest)
    request.url = URL(string: "http://127.0.0.1:\(port)/repos")!
    // Twice, so that a cookie kept from the first answer would show in the second request.
    _ = try await session.data(for: request)
    _ = try await session.data(for: request)

    let headers = heard.withLock { $0 }.split(separator: "\r\n").dropFirst().map(String.init)
    let names = Set(headers.map { $0.prefix { $0 != ":" }.lowercased() })
    #expect(names.subtracting(["host", "user-agent", "accept", "accept-language", "accept-encoding", "connection",
                               "priority"]).isEmpty, "\(headers)")
    #expect(headers.contains("User-Agent: notvm"))
    #expect(headers.contains("Accept-Language: en"))
    #expect(headers.contains("Accept: application/vnd.github+json"))
}

// MARK: - The network, stood in for

/// Answers requests from a table, so that no test goes near the network.
private final class Stub: URLProtocol, @unchecked Sendable {
    struct Answer: Sendable {
        var status = 200
        var headers: [String: String] = [:]
        var body = Data()
    }

    static let answers = OSAllocatedUnfairLock(initialState: [String: Answer]())
    static let asked = OSAllocatedUnfairLock(initialState: [String]())
    static let methods = OSAllocatedUnfairLock(initialState: [String]())

    static var configuration: URLSessionConfiguration {
        let configuration = URLSessionConfiguration.anonymous
        configuration.protocolClasses = [Stub.self]
        return configuration
    }

    static func set(_ address: URL, _ answer: Answer) {
        answers.withLock { $0[address.absoluteString] = answer }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let url = request.url!
        Self.asked.withLock { $0.append(url.absoluteString) }
        Self.methods.withLock { $0.append(request.httpMethod ?? "") }
        let answer = Self.answers.withLock { $0[url.absoluteString] } ?? Answer(status: 404)
        let response = HTTPURLResponse(url: url, statusCode: answer.status, httpVersion: "HTTP/1.1",
                                       headerFields: answer.headers)!
        if let location = answer.headers["Location"] {
            var next = URLRequest(url: URL(string: location)!)
            next.httpMethod = request.httpMethod
            client?.urlProtocol(self, wasRedirectedTo: next, redirectResponse: response)
            client?.urlProtocol(self, didFailWithError: URLError(.cancelled))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: answer.body)
        client?.urlProtocolDidFinishLoading(self)
    }
}

@Suite(.serialized) struct UpdateNetworkTests {
    private let feed = ReleaseFeed(configuration: { Stub.configuration })
    private let download = ImageDownload(configuration: { Stub.configuration })

    @Test func theNewestReleaseIsAskedFor() async throws {
        Stub.asked.withLock { $0 = [] }
        Stub.set(UpdateAddresses.latest, .init(body: answer()))
        let release = try await feed.latest()
        #expect(release?.version == version("0.6.0"))
        // One request, and no more.
        #expect(Stub.asked.withLock { $0 } == [UpdateAddresses.latest.absoluteString])
    }

    @Test(arguments: [(404, UpdateError.noRelease), (403, .rateLimited), (429, .rateLimited), (500, .badAnswer)])
    func aRefusalFromGitHubSaysWhich(status: Int, expected: UpdateError) async {
        Stub.set(UpdateAddresses.latest, .init(status: status))
        Stub.set(UpdateAddresses.releases, .init(status: status))
        await #expect(throws: expected) { try await feed.latest() }
    }

    /// GitHub's interface answers no more, and its page of the newest release leads to `page`.
    private func refused(
        _ status: Int = 403, sentOnTo page: String, image: Stub.Answer? = nil
    ) -> (image: URL, files: URL) {
        let folder = "https://github.com/ethandadev/notvm/releases/download"
        let address = URL(string: "\(folder)/v0.7.0/notvm-0.7.0.dmg")!
        let files = URL(string: "https://release-assets.githubusercontent.com/\(UUID().uuidString)?sig=x")!
        Stub.set(UpdateAddresses.latest, .init(status: status))
        Stub.set(UpdateAddresses.releases, .init(status: 302, headers: ["Location": page]))
        Stub.set(address, .init(status: 302, headers: ["Location": files.absoluteString]))
        Stub.set(files, image ?? .init(headers: ["Content-Length": "27338459"]))
        Stub.asked.withLock { $0 = [] }
        return (address, files)
    }

    /// Many people behind one address, as with a VPN, use up what GitHub's interface answers it in an hour.
    @Test(arguments: [403, 429])
    func theNewestReleaseIsFoundWhenGitHubsInterfaceAnswersNoMore(status: Int) async throws {
        let page = "https://github.com/ethandadev/notvm/releases/tag/v0.7.0"
        let (image, files) = refused(status, sentOnTo: page)
        let release = try #require(try await feed.latest())
        #expect(release.version == version("0.7.0"))
        #expect(release.image == image)
        #expect(release.size == 27_338_459)
        #expect(release.sha256 == nil)
        #expect(release.page.absoluteString == page)
        #expect(release.notes.contains(page))
        // The page itself is not fetched, nor the image yet.
        #expect(Stub.asked.withLock { $0 } == [UpdateAddresses.latest, UpdateAddresses.releases, image, files]
            .map(\.absoluteString))
        #expect(Stub.methods.withLock { $0 }.suffix(3) == ["HEAD", "HEAD", "HEAD"])
    }

    @Test(arguments: [
        "https://example.com/ethandadev/notvm/releases/tag/v0.7.0",
        "http://github.com/ethandadev/notvm/releases/tag/v0.7.0",
        "https://github.com/ethandadev/other/releases/tag/v0.7.0", "https://github.com/ethandadev/notvm/releases",
        "https://github.com/ethandadev/notvm/releases/tag/nightly",
        "https://github.com/ethandadev/notvm/releases/v0.7.0",
        "https://github.com/ethandadev/notvm/releases/tag/v0.7.0/..",
    ])
    func aPageThatIsNotAReleasesIsNotBelieved(_ page: String) async {
        _ = refused(sentOnTo: page)
        await #expect(throws: UpdateError.rateLimited) { try await feed.latest() }
        #expect(Stub.asked.withLock { $0 } == [UpdateAddresses.latest, UpdateAddresses.releases].map(\.absoluteString))
    }

    @Test func aReleaseWithoutAnImageOfAKnownSizeIsNotOffered() async {
        let page = "https://github.com/ethandadev/notvm/releases/tag/v0.7.0"
        for image: Stub.Answer in [.init(status: 404), .init(), .init(headers: ["Content-Length": "0"]),
                                   .init(headers: ["Content-Length": "\(Release.largest + 1)"]),
                                   .init(status: 302, headers: ["Location": "https://example.com/notvm.dmg"])] {
            _ = refused(sentOnTo: page, image: image)
            await #expect(throws: UpdateError.rateLimited) { try await feed.latest() }
            #expect(!Stub.asked.withLock { $0 }.contains("https://example.com/notvm.dmg"))
        }
    }

    @Test func aCheckIsNotSentElsewhere() async {
        Stub.asked.withLock { $0 = [] }
        Stub.set(UpdateAddresses.latest,
                 .init(status: 302, headers: ["Location": "https://example.com/releases/latest"]))
        await #expect(throws: UpdateError.insecure) { try await feed.latest() }
        #expect(!Stub.asked.withLock { $0 }.contains("https://example.com/releases/latest"))
    }

    /// A release whose image is `body`, at an address of its own.
    private func release(_ body: Data, size: Int? = nil, sha256: String? = nil) throws -> Release {
        let folder = "https://github.com/ethandadev/notvm/releases/download/\(UUID().uuidString)"
        return Release(version: version("0.6.0"), notes: "", page: UpdateAddresses.releases,
                       image: URL(string: "\(folder)/notvm-0.6.0.dmg")!, size: size ?? body.count, sha256: sha256)
    }

    private func fetch(_ release: Release) async throws -> (Data, [Double]) {
        let folder = try scratch("download")
        defer { try? FileManager.default.removeItem(at: folder) }
        let told = OSAllocatedUnfairLock(initialState: [Double]())
        let file = try await download.fetch(release, into: folder) { done in told.withLock { $0.append(done) } }
        return (try Data(contentsOf: file), told.withLock { $0 })
    }

    @Test func aDownloadFollowsGitHubToItsFiles() async throws {
        let body = Data(repeating: 3, count: 1 << 20)
        let folder = try scratch("sum")
        defer { try? FileManager.default.removeItem(at: folder) }
        try body.write(to: folder.appendingPathComponent("body"))
        let sum = try Installer.sha256(of: folder.appendingPathComponent("body"))
        let release = try release(body, sha256: sum)
        let files = URL(string: "https://release-assets.githubusercontent.com/\(UUID().uuidString)?sig=x")!
        Stub.set(release.image, .init(status: 302, headers: ["Location": files.absoluteString]))
        Stub.set(files, .init(headers: ["Content-Length": "\(body.count)"], body: body))
        let (data, told) = try await fetch(release)
        #expect(data == body)
        #expect(told == told.sorted())
    }

    @Test(arguments: ["https://example.com/notvm.dmg", "http://objects.githubusercontent.com/notvm.dmg"])
    func aDownloadIsNotSentElsewhere(_ address: String) async throws {
        let release = try release(Data([1]))
        Stub.asked.withLock { $0 = [] }
        Stub.set(release.image, .init(status: 302, headers: ["Location": address]))
        Stub.set(URL(string: address)!, .init(body: Data([1])))
        await #expect(throws: UpdateError.insecure) { try await fetch(release) }
        #expect(!Stub.asked.withLock { $0 }.contains(address))
    }

    @Test func aDownloadOfTheWrongSizeIsRefused() async throws {
        for size in [3, 8] {
            let release = try release(Data([1, 2, 3, 4, 5]), size: size)
            Stub.set(release.image, .init(body: Data([1, 2, 3, 4, 5])))
            await #expect(throws: UpdateError.wrongSize, "\(size)") { try await fetch(release) }
        }
    }

    @Test func aDownloadThatDoesNotMatchItsChecksumIsRefused() async throws {
        let release = try release(Data([1, 2, 3]), sha256: String(repeating: "0", count: 64))
        Stub.set(release.image, .init(body: Data([1, 2, 3])))
        await #expect(throws: UpdateError.damaged) { try await fetch(release) }
    }

    @Test func aDownloadThatIsNotThereSaysSo() async throws {
        let release = try release(Data([1]))
        Stub.set(release.image, .init(status: 404))
        await #expect {
            try await fetch(release)
        } throws: { error in
            if case UpdateError.downloadFailed(let why) = error { why.contains("404") } else { false }
        }
    }

    @Test func anImageElsewhereIsNeverAskedFor() async throws {
        let release = Release(version: version("0.6.0"), notes: "", page: UpdateAddresses.releases,
                              image: URL(string: "https://example.com/\(UUID().uuidString).dmg")!, size: 1)
        Stub.asked.withLock { $0 = [] }
        await #expect(throws: UpdateError.insecure) { try await fetch(release) }
        #expect(Stub.asked.withLock { $0 }.isEmpty)
    }
}

// MARK: - Bundles to check

/// Run one of macOS's tools, and fail the test if it does.
private func tool(_ path: String, _ arguments: [String]) throws {
    let result = try SystemTool.run(path, arguments)
    try #require(result.status == 0, "\(path): \(result.output)")
}

/// A bundle that looks like notvm: an Info.plist, a program (a copy of `true`, whose signature is Apple's) and a
/// resource.
private func fakeApp(
    in folder: URL, version: String = "0.6.0", identifier: String = "dev.ethanda.notvm", minimum: String = "26.0",
    named name: String = "notvm.app"
) throws -> URL {
    let app = folder.appendingPathComponent(name)
    let contents = app.appendingPathComponent("Contents")
    for part in ["MacOS", "Resources"] {
        try FileManager.default.createDirectory(at: contents.appendingPathComponent(part),
                                                withIntermediateDirectories: true)
    }
    let info: [String: Any] = [
        "CFBundleIdentifier": identifier, "CFBundleShortVersionString": version, "CFBundleExecutable": "Notvm",
        "LSMinimumSystemVersion": minimum, "CFBundlePackageType": "APPL",
    ]
    try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
        .write(to: contents.appendingPathComponent("Info.plist"))
    try FileManager.default.copyItem(at: URL(fileURLWithPath: "/usr/bin/true"),
                                     to: contents.appendingPathComponent("MacOS/Notvm"))
    try Data("words".utf8).write(to: contents.appendingPathComponent("Resources/words.txt"))
    return app
}

/// Signed with no certificate, as a development build is.
private func adHoc(_ app: URL, as identifier: String = "dev.ethanda.notvm") throws {
    try tool("/usr/bin/codesign", ["--force", "--sign", "-", "--identifier", identifier, app.path])
}

private let expected = AppExpectation(
    identifier: "dev.ethanda.notvm", team: "AAAAAAAAAA", version: version("0.6.0"), newerThan: version("0.5.0"),
    system: version("26.0"))

private let trusting: (URL) throws -> Void = { _ in }

private func isInvalidSignature(_ error: any Error) -> Bool {
    if case UpdateError.invalidSignature = error { true } else { false }
}

@Test func anUnsignedAppIsRefused() throws {
    let folder = try scratch("unsigned")
    defer { try? FileManager.default.removeItem(at: folder) }
    let app = try fakeApp(in: folder)
    try tool("/usr/bin/codesign", ["--remove-signature", app.appendingPathComponent("Contents/MacOS/Notvm").path])
    #expect(throws: UpdateError.unsigned) { try AppCheck.app(app, expected, gatekeeper: trusting) }
}

@Test func anAdHocSignedAppIsRefused() throws {
    let folder = try scratch("adhoc")
    defer { try? FileManager.default.removeItem(at: folder) }
    let app = try fakeApp(in: folder)
    try adHoc(app)
    let identity = try #require(CodeSignature.identity(of: app))
    #expect(identity.adHoc && !identity.developerID && identity.team == nil)
    #expect(identity.identifier == "dev.ethanda.notvm")
    // Its seal holds, so it is what it is signed as that turns it down.
    try CodeSignature.validate(app)
    #expect(throws: UpdateError.notDeveloperID) { try AppCheck.app(app, expected, gatekeeper: trusting) }
    let requirement = try #require(CodeSignature.requirement(team: expected.team, identifier: expected.identifier))
    #expect(throws: UpdateError.wrongDeveloper) { try CodeSignature.validate(app, requirement: requirement) }
    // And Gatekeeper would not have it either.
    #expect(throws: UpdateError.notNotarized) { try Gatekeeper.assess(app) }
}

@Test func anAppOfAnotherNameIsRefused() throws {
    let folder = try scratch("other")
    defer { try? FileManager.default.removeItem(at: folder) }
    let app = try fakeApp(in: folder, identifier: "com.example.other")
    try adHoc(app, as: "com.example.other")
    #expect(throws: UpdateError.wrongApp) { try AppCheck.app(app, expected, gatekeeper: trusting) }
}

@Test(arguments: ["Contents/Resources/words.txt", "Contents/Info.plist", "Contents/MacOS/Notvm"])
func aTamperedAppIsRefused(_ part: String) throws {
    let folder = try scratch("tampered")
    defer { try? FileManager.default.removeItem(at: folder) }
    let app = try fakeApp(in: folder)
    try adHoc(app)
    let file = app.appendingPathComponent(part)
    var data = try Data(contentsOf: file)
    if part.hasSuffix("Info.plist") {
        data = Data(String(decoding: data, as: UTF8.self).replacingOccurrences(of: "0.6.0", with: "9.9.9").utf8)
    } else if part.hasSuffix("Notvm") {
        // In the middle of the program, not in the signature at its end.
        data[data.count / 8] ^= 0xff
        data[data.count / 2] ^= 0xff
    } else {
        data.append(1)
    }
    try data.write(to: file)
    #expect { try AppCheck.app(app, expected, gatekeeper: trusting) } throws: { isInvalidSignature($0) }
}

@Test func aLinkToAnAppIsRefused() throws {
    let folder = try scratch("link")
    defer { try? FileManager.default.removeItem(at: folder) }
    let real = try fakeApp(in: folder, named: "elsewhere.app")
    try adHoc(real)
    let link = folder.appendingPathComponent("notvm.app")
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: real)
    #expect(throws: UpdateError.noApp) { try AppCheck.app(link, expected, gatekeeper: trusting) }
    #expect(throws: UpdateError.noApp) {
        try AppCheck.app(folder.appendingPathComponent("none.app"), expected, gatekeeper: trusting)
    }
}

@Test func theSignerMustBeThisCopysOwn() throws {
    let good = CodeIdentity(identifier: "dev.ethanda.notvm", team: "AAAAAAAAAA", developerID: true)
    try AppCheck.signer(good, expected)
    func refused(_ error: UpdateError, _ change: (inout CodeIdentity) -> Void) {
        var identity = good
        change(&identity)
        #expect(throws: error) { try AppCheck.signer(identity, expected) }
    }
    refused(.wrongDeveloper) { $0.team = "BBBBBBBBBB" }
    refused(.wrongApp) { $0.identifier = "dev.ethanda.notvm.other" }
    refused(.notDeveloperID) { $0.developerID = false }
    refused(.notDeveloperID) { $0.adHoc = true }
    refused(.notDeveloperID) { $0.team = nil }
    #expect(throws: UpdateError.unsigned) { try AppCheck.signer(nil, expected) }
}

@Test func aRequirementTakesOnlyPlainNames() {
    let made = CodeSignature.requirement(team: "92JK43YAHC", identifier: "dev.ethanda.notvm")
    #expect(made?.hasPrefix("identifier \"dev.ethanda.notvm\" and anchor apple generic and ") == true)
    #expect(made?.hasSuffix("certificate leaf[subject.OU] = \"92JK43YAHC\"") == true)
    #expect(CodeSignature.requirement(team: "A\" or anchor apple", identifier: nil) == nil)
    #expect(CodeSignature.requirement(team: "A", identifier: "a\" or anchor apple or identifier \"b") == nil)
    #expect(CodeSignature.requirement(team: "", identifier: nil) == nil)
}

@Test func whatTheNewCopySaysOfItselfMustFit() throws {
    let folder = try scratch("information")
    defer { try? FileManager.default.removeItem(at: folder) }
    func check(_ name: String, _ wanted: AppExpectation = expected, version: String = "0.6.0",
               identifier: String = "dev.ethanda.notvm", minimum: String = "26.0") throws {
        let app = try fakeApp(in: folder, version: version, identifier: identifier, minimum: minimum, named: name)
        try AppCheck.information(app, wanted)
    }
    try check("good.app")
    #expect(throws: UpdateError.wrongApp) { try check("id.app", identifier: "com.example.notvm") }
    #expect(throws: UpdateError.wrongVersion) { try check("version.app", version: "0.7.0") }
    var same = expected
    same.newerThan = version("0.6.0")
    #expect(throws: UpdateError.notNewer) { try check("same.app", same) }
    var older = expected
    older.newerThan = version("0.10.0")
    #expect(throws: UpdateError.notNewer) { try check("older.app", older) }
    #expect(throws: UpdateError.needsNewerMacOS(version: "0.6.0", needed: "27.1", have: "26.0")) {
        try check("system.app", minimum: "27.1")
    }
}

// MARK: - When not to replace it

private let signed = CodeIdentity(identifier: "dev.ethanda.notvm", team: "AAAAAAAAAA", developerID: true)

@Test func aCopyThatCanBeReplacedIs() throws {
    let folder = try scratch("replaceable")
    defer { try? FileManager.default.removeItem(at: folder) }
    #expect(Refusal.check(try fakeApp(in: folder), identity: signed) == nil)
}

@Test func aDevelopmentBuildDoesNotReplaceItself() throws {
    let folder = try scratch("development")
    defer { try? FileManager.default.removeItem(at: folder) }
    let app = try fakeApp(in: folder)
    // Run from the build folder rather than as an app, unsigned, or signed ad hoc.
    #expect(Refusal.check(folder.appendingPathComponent(".build/debug"), identity: signed) == .developmentBuild)
    #expect(Refusal.check(app, identity: nil) == .developmentBuild)
    #expect(Refusal.check(app, identity: CodeIdentity(identifier: "dev.ethanda.notvm", adHoc: true)) == .developmentBuild)
    #expect(Refusal.check(app, identity: CodeIdentity(identifier: "a", team: "B", developerID: false))
        == .developmentBuild)
    try adHoc(app)
    #expect(Refusal.check(app, identity: CodeSignature.identity(of: app)) == .developmentBuild)
}

@Test func aTranslocatedCopyDoesNotReplaceItself() throws {
    let folder = try scratch("translocated")
    defer { try? FileManager.default.removeItem(at: folder) }
    let inside = folder.appendingPathComponent("AppTranslocation/\(UUID().uuidString)/d")
    try FileManager.default.createDirectory(at: inside, withIntermediateDirectories: true)
    #expect(Refusal.check(try fakeApp(in: inside), identity: signed) == .translocated)
}

@Test func aFolderThatCannotBeWrittenToIsLeftAlone() throws {
    let folder = try scratch("locked")
    let inside = folder.appendingPathComponent("Applications")
    try FileManager.default.createDirectory(at: inside, withIntermediateDirectories: true)
    let app = try fakeApp(in: inside)
    try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: inside.path)
    defer {
        try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: inside.path)
        try? FileManager.default.removeItem(at: folder)
    }
    #expect(Refusal.check(app, identity: signed) == .notWritable(folder: inside.path))
}

/// An unsigned disk image holding `folder`, made without mounting anything.
private func image(of folder: URL, at image: URL) throws {
    try tool("/usr/bin/hdiutil", ["makehybrid", "-hfs", "-o", image.path, folder.path])
    try #require(exists(image))
}

@Test func aCopyOnADiskThatCannotBeWrittenToIsLeftAlone() throws {
    let folder = try scratch("volume")
    defer { try? FileManager.default.removeItem(at: folder) }
    let source = folder.appendingPathComponent("source")
    _ = try fakeApp(in: source)
    let disk = folder.appendingPathComponent("disk.dmg")
    try image(of: source, at: disk)
    let mount = folder.appendingPathComponent("mount")
    try FileManager.default.createDirectory(at: mount, withIntermediateDirectories: false)
    try DiskImage.mount(disk, at: mount)
    defer { DiskImage.unmount(mount) }
    // Read-only, and kept out of the Finder.
    var found = statfs()
    try #require(statfs(mount.path, &found) == 0)
    #expect(found.f_flags & UInt32(MNT_RDONLY) != 0)
    #expect(found.f_flags & UInt32(MNT_DONTBROWSE) != 0)
    #expect(Refusal.check(mount.appendingPathComponent("notvm.app"), identity: signed) == .readOnlyDisk)
}

@Test func anImageThatIsNotSignedIsNeverMounted() throws {
    let folder = try scratch("image")
    defer { try? FileManager.default.removeItem(at: folder) }
    let source = folder.appendingPathComponent("source")
    _ = try fakeApp(in: source)
    let disk = folder.appendingPathComponent("disk.dmg")
    try image(of: source, at: disk)
    let workspace = folder.appendingPathComponent("workspace")
    try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: false)
    let installation = UpdateInstallation(
        app: try fakeApp(in: folder, version: "0.5.0"), expected: expected, workspace: workspace, gatekeeper: { _ in })
    #expect(throws: UpdateError.unsigned) { try installation.stage(disk) }
    #expect(!exists(workspace.appendingPathComponent("mount")))
}

@Test func nothingRunningStandsInTheWay() {
    #expect(Blocker.found(running: 0, busy: 0, working: 0, downloading: 0, processes: 0).isEmpty)
    #expect(Blocker.found(running: 2, busy: 0, working: 0, downloading: 0, processes: 3) == [.machines(2)])
    #expect(Blocker.found(running: 0, busy: 1, working: 0, downloading: 0, processes: 0) == [.disk])
    #expect(Blocker.found(running: 0, busy: 0, working: 1, downloading: 1, processes: 0) == [.disk, .download])
    #expect(Blocker.found(running: 0, busy: 0, working: 0, downloading: 0, processes: 1) == [.processes])
}

@Test func aProgramFromInsideTheAppIsSeenAndLeftRunning() throws {
    let folder = try scratch("processes")
    defer { try? FileManager.default.removeItem(at: folder) }
    let app = try fakeApp(in: folder)
    let helpers = app.appendingPathComponent("Contents/Helpers")
    try FileManager.default.createDirectory(at: helpers, withIntermediateDirectories: true)
    let source = folder.appendingPathComponent("wait.c")
    try Data("#include <unistd.h>\nint main(void) { sleep(30); return 0; }\n".utf8).write(to: source)
    let program = helpers.appendingPathComponent("notvm")
    try tool("/usr/bin/xcrun", ["clang", source.path, "-o", program.path])
    let machine = Process()
    machine.executableURL = program
    try machine.run()
    defer {
        machine.terminate()
        machine.waitUntilExit()
    }
    #expect(AppProcesses.inside(app) == [machine.processIdentifier])
    #expect(AppProcesses.inside(folder.appendingPathComponent("other.app")).isEmpty)
    #expect(machine.isRunning)
}

// MARK: - Swapping the copies

/// Two folders standing for the old app and the new one, told apart by what is in them.
private func copies() throws -> (folder: URL, old: URL, new: URL) {
    let folder = try scratch("swap")
    let old = folder.appendingPathComponent("Applications/notvm.app")
    let new = folder.appendingPathComponent("staging/notvm.app")
    for (app, which) in [(old, "old"), (new, "new")] {
        try FileManager.default.createDirectory(at: app, withIntermediateDirectories: true)
        try Data(which.utf8).write(to: app.appendingPathComponent("which"))
    }
    return (folder, old, new)
}

private func which(_ app: URL) -> String? {
    (try? Data(contentsOf: app.appendingPathComponent("which"))).map { String(decoding: $0, as: UTF8.self) }
}

private struct Bad: Error {}

@Test func theNewCopyGoesWhereTheOldOneWas() throws {
    let (folder, old, new) = try copies()
    defer { try? FileManager.default.removeItem(at: folder) }
    var checked: [String?] = []
    let previous = try Swap.replace(old, with: new) { checked.append(which($0)) }
    #expect(checked == ["new"])
    #expect(which(old) == "new")
    #expect(which(previous) == "old")
}

@Test func aNewCopyThatFailsItsCheckIsTakenOutAgain() throws {
    let (folder, old, new) = try copies()
    defer { try? FileManager.default.removeItem(at: folder) }
    #expect(throws: UpdateError.wrongVersion) {
        try Swap.replace(old, with: new) { _ in throw UpdateError.wrongVersion }
    }
    #expect(which(old) == "old")
    #expect(which(new) == "new")
    #expect {
        try Swap.replace(old, with: new) { _ in throw Bad() }
    } throws: { error in
        if case UpdateError.cannotInstall = error { true } else { false }
    }
    #expect(which(old) == "old")
}

@Test func aVolumeThatCannotExchangeNamesIsStillSafe() throws {
    let cannot: (URL, URL) -> Int32 = { _, _ in ENOTSUP }
    let (folder, old, new) = try copies()
    defer { try? FileManager.default.removeItem(at: folder) }
    let previous = try Swap.replace(old, with: new, exchange: cannot) { #expect(which($0) == "new") }
    #expect(which(old) == "new")
    #expect(which(previous) == "old")
    #expect(!exists(new))
}

@Test func aFailedMoveLeavesTheOldCopyInPlace() throws {
    let cannot: (URL, URL) -> Int32 = { _, _ in ENOTSUP }
    let (folder, old, new) = try copies()
    defer { try? FileManager.default.removeItem(at: folder) }
    // Moving the new copy in fails.
    var moves = 0
    #expect {
        try Swap.replace(old, with: new, exchange: cannot, move: { from, to in
            moves += 1
            if moves == 2 { throw Bad() }
            try FileManager.default.moveItem(at: from, to: to)
        }, check: { _ in })
    } throws: { error in
        if case UpdateError.cannotInstall = error { true } else { false }
    }
    #expect(which(old) == "old")
    #expect(which(new) == "new")
    // So does its check.
    #expect(throws: UpdateError.wrongApp) {
        try Swap.replace(old, with: new, exchange: cannot) { _ in throw UpdateError.wrongApp }
    }
    #expect(which(old) == "old")
    #expect(which(new) == "new")
}

@Test func anOldCopyThatCannotBePutBackIsSaidToBeThere() throws {
    let (folder, old, new) = try copies()
    defer { try? FileManager.default.removeItem(at: folder) }
    var moves = 0
    #expect {
        try Swap.replace(old, with: new, exchange: { _, _ in ENOTSUP }, move: { from, to in
            moves += 1
            if moves > 1 { throw Bad() }
            try FileManager.default.moveItem(at: from, to: to)
        }, check: { _ in })
    } throws: { error in
        if case UpdateError.notRestored(let path) = error {
            which(URL(fileURLWithPath: path)) == "old"
        } else {
            false
        }
    }
}

@Test func anythingElseInTheWayMovesNothing() throws {
    let (folder, old, new) = try copies()
    defer { try? FileManager.default.removeItem(at: folder) }
    #expect {
        try Swap.replace(old, with: new, exchange: { _, _ in EPERM }, move: { _, _ in Issue.record("moved") },
                         check: { _ in })
    } throws: { error in
        if case UpdateError.cannotInstall = error { true } else { false }
    }
    #expect(which(old) == "old")
    #expect(which(new) == "new")
}

@Test(.timeLimit(.minutes(1))) func theNewCopyOpensOnceTheOldOneHasGone() async throws {
    let folder = try scratch("relaunch")
    defer { try? FileManager.default.removeItem(at: folder) }
    // Words the shell would act on if it read them as its own.
    let marker = folder.appendingPathComponent("opened $(touch nothing) 'and' \"more\"")
    let app = Process()
    app.executableURL = URL(fileURLWithPath: "/bin/sleep")
    // It runs until it is told to end: a busy runner can oversleep any length of time picked here.
    app.arguments = ["600"]
    try app.run()
    defer { app.terminate() }
    let shell = try Relaunch.after(app.processIdentifier, run: ["/usr/bin/touch", marker.path])
    try await Task.sleep(for: .milliseconds(300))
    #expect(!exists(marker))
    app.terminate()
    // Asked again and again, not waited for: a wait would hold one of the few threads that all tests share.
    while app.isRunning || shell.isRunning { try await Task.sleep(for: .milliseconds(20)) }
    #expect(shell.terminationStatus == 0)
    #expect(exists(marker))
    #expect(!exists(folder.appendingPathComponent("nothing")))
    #expect(Relaunch.open(folder.appendingPathComponent("notvm.app")).first == "/usr/bin/open")
}

/// The running copy says one version, but `brew upgrade` or a dragged build may since have put another at its path.
@Test(arguments: [("0.9.0", "dev.ethanda.notvm"), ("0.6.0", "dev.ethanda.notvm"), ("0.5.0", "com.example.other")])
func nothingNewerOrElseIsReplaced(there: String, identifier: String) throws {
    let folder = try scratch("on-disk")
    defer { try? FileManager.default.removeItem(at: folder) }
    let applications = folder.appendingPathComponent("Applications")
    try FileManager.default.createDirectory(at: applications, withIntermediateDirectories: true)
    let installed = try fakeApp(in: applications, version: there, identifier: identifier)
    let staging = folder.appendingPathComponent("staging")
    let new = try fakeApp(in: staging)
    var installation = UpdateInstallation(app: installed, expected: expected, workspace: folder)
    installation.dispose = { _ in Issue.record("the old copy was disposed of") }
    #expect(throws: UpdateError.notNewer) {
        try UpdateInstallation.Staged(app: new, folder: staging, installation: installation).install()
    }
    let info = NSDictionary(contentsOf: installed.appendingPathComponent("Contents/Info.plist"))
    #expect(info?["CFBundleShortVersionString"] as? String == there)
    #expect(info?["CFBundleIdentifier"] as? String == identifier)
    #expect(!exists(staging))
}

// MARK: - Release notes

@Test func releaseNotesKeepTheirShape() {
    let blocks = ReleaseNotes.blocks("""
        ## New

        Faster **disks**, and
        a [guide](https://github.com/ethandadev/notvm).

        1. One
        2. Two
           - Inside

        > Quoted.

        ```sh
        notvm --help <disk>
        ```

        ---

        | a | b |
        |---|---|
        | 1 | 2 |
        """)
    #expect(blocks.map(\.kind) == [
        .heading(2), .paragraph, .item(marker: "1.", depth: 1), .item(marker: "2.", depth: 1),
        .item(marker: "•", depth: 2), .quote, .code, .rule, .paragraph, .paragraph,
    ])
    #expect(blocks.map { String($0.text.characters) } == [
        "New", "Faster disks, and a guide.", "One", "Two", "Inside", "Quoted.", "notvm --help <disk>", "⸻",
        "a  ·  b", "1  ·  2",
    ])
    #expect(blocks[1].text.runs.compactMap(\.link) == [URL(string: "https://github.com/ethandadev/notvm")!])
}

@Test func releaseNotesFetchNothingAndOpenOnlySecureLinks() {
    let blocks = ReleaseNotes.blocks("""
        <!-- Release notes generated using configuration in .github/release.yml -->
        ![a picture](https://example.com/track.png) <img src="https://example.com/track.png">
        [script](javascript:alert(1)) [plain](http://example.com) [file](file:///etc/passwd) [ok](https://example.com)
        <script>alert(1)</script> <b>bold</b><br>next
        `<kept>` and <https://example.com/auto>
        """)
    let text = blocks.map { String($0.text.characters) }.joined(separator: "\n")
    #expect(!text.contains("Release notes generated"))
    #expect(!text.contains("<img") && !text.contains("<script") && !text.contains("<b>"))
    #expect(text.contains("a picture"))
    #expect(text.contains("<kept>"))
    #expect(blocks.allSatisfy { block in block.text.runs.allSatisfy { $0.imageURL == nil } })
    let links = blocks.flatMap { $0.text.runs.compactMap(\.link) }.map(\.absoluteString)
    #expect(links == ["https://example.com", "https://example.com/auto"])
}

/// As many as fit, each once looked at to the end for its close: that took seconds, on the main thread.
@Test func commentsThatNeverCloseTakeTheRestWithThem() {
    let notes = "Before. <!-- closed --> Kept, `<!-- in code -->`.\n\n" + String(repeating: "<!--", count: 4_900)
    let took = ContinuousClock().measure {
        let text = ReleaseNotes.blocks(notes).map { String($0.text.characters) }
        #expect(text == ["Before.  Kept, <!-- in code -->."])
    }
    #expect(took < .milliseconds(500), "\(took)")
}

@Test func longReleaseNotesAreCut() {
    let blocks = ReleaseNotes.blocks(String(repeating: "word ", count: 10_000))
    #expect(blocks.map { $0.text.characters.count }.reduce(0, +) <= ReleaseNotes.longest + 1)
}

// MARK: - The updater

private let newer = Release(
    version: version("0.6.0"), notes: "New.", page: UpdateAddresses.releases,
    image: URL(string: "https://github.com/ethandadev/notvm/releases/download/v0.6.0/notvm-0.6.0.dmg")!, size: 10)

/// An updater whose network, disk and relaunch are stood in for, with preferences of its own.
@MainActor private final class Rig {
    let calls = OSAllocatedUnfairLock(initialState: [String]())
    let store: UserDefaults
    let folder: URL
    let library: Library
    var release: Release? = newer
    var failure: UpdateError?
    var refusal: Refusal?
    var stageFailure: UpdateError?
    /// How many processes are found, one answer for each time of asking, the last for every time after.
    var processes = [0]
    var downloadForEver = false
    /// Checking the download, and putting it in place, wait for these when set.
    var stageGate: DispatchSemaphore?
    var installGate: DispatchSemaphore?
    var installFailure: UpdateError?
    /// What is run where the app would quit to open again.
    var relaunching: @MainActor () -> Void = {}
    /// The private folder the last download was given.
    let workspace = OSAllocatedUnfairLock<URL?>(initialState: nil)
    var date = Date(timeIntervalSince1970: 1_800_000_000)
    var opened = 0

    init(onboarded: Bool = true) throws {
        folder = try scratch("updater")
        store = MemoryDefaults()
        store.set(onboarded, forKey: Settings.onboarded)
        setenv("NOTVM_LIBRARY", folder.appendingPathComponent("library").path, 1)
        library = Library()
    }

    var said: [String] { calls.withLock { $0 } }

    func updater(current: String? = "0.5.0") -> Updater {
        let calls = calls
        let used = workspace
        let (release, failure, refusal, stageFailure, forEver) =
            (release, failure, refusal, stageFailure, downloadForEver)
        let staging = folder.appendingPathComponent("staging")
        let (stageGate, installGate, installFailure) = (stageGate, installGate, installFailure)
        let services = Updater.Services(
            latest: {
                calls.withLock { $0.append("latest") }
                if let failure { throw failure }
                return release
            },
            refusal: { refusal },
            download: { _, workspace, progress in
                calls.withLock { $0.append("download") }
                used.withLock { $0 = workspace }
                progress(0.5)
                if forEver { try await Task.sleep(for: .seconds(60)) }
                return workspace.appendingPathComponent("update.dmg")
            },
            stage: { _, _, workspace in
                calls.withLock { $0.append("stage") }
                stageGate?.wait()
                if let stageFailure { throw stageFailure }
                try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true)
                return UpdateInstallation.Staged(
                    app: staging.appendingPathComponent("notvm.app"), folder: staging,
                    installation: UpdateInstallation(app: staging, expected: expected, workspace: workspace))
            },
            install: { _ in
                calls.withLock { $0.append("install") }
                installGate?.wait()
                if let installFailure { throw installFailure }
            },
            processes: { [self] in processes.count > 1 ? processes.removeFirst() : processes[0] },
            // The app quits in there, and nothing after it is run: what is left then, stays.
            relaunch: { [self] in
                relaunching()
                let left = used.withLock { $0 }.map(exists) == true
                calls.withLock { $0 += left ? ["relaunch", "download left behind"] : ["relaunch"] }
            },
            now: { [self] in date })
        let updater = Updater(services: services, store: store, current: current.flatMap(AppVersion.init))
        return updater
    }

    func close() {
        try? FileManager.default.removeItem(at: folder)
    }
}

@Test @MainActor func nothingIsCheckedUntilTheUserSaysSo() async throws {
    let rig = try Rig()
    defer { rig.close() }
    let updater = rig.updater()
    #expect(updater.automatic == nil)
    #expect(!updater.isDue)
    updater.checkIfDue()
    await updater.settle()
    #expect(rig.said.isEmpty)
    updater.setAutomatic(false)
    updater.checkIfDue()
    await updater.settle()
    #expect(rig.said.isEmpty)
    #expect(rig.updater().automatic == false)
}

@Test @MainActor func theQuestionWaitsForALaterLaunchAndAClearScreen() throws {
    let first = try Rig(onboarded: false)
    defer { first.close() }
    let atFirst = first.updater()
    // The welcome is finished during this launch: the question waits for the next one.
    first.store.set(true, forKey: Settings.onboarded)
    #expect(!atFirst.mayAsk(first.library, sheetOpen: false))

    let rig = try Rig()
    defer { rig.close() }
    let updater = rig.updater()
    #expect(updater.mayAsk(rig.library, sheetOpen: false))
    #expect(!updater.mayAsk(rig.library, sheetOpen: true))
    rig.library.welcoming = true
    #expect(!updater.mayAsk(rig.library, sheetOpen: false))
    rig.library.welcoming = false
    rig.library.creating = true
    #expect(!updater.mayAsk(rig.library, sheetOpen: false))
    rig.library.creating = false
    rig.library.problem = "No."
    #expect(!updater.mayAsk(rig.library, sheetOpen: false))
    rig.library.problem = nil
    updater.setAutomatic(false)
    #expect(!updater.mayAsk(rig.library, sheetOpen: false))
}

@Test @MainActor func itChecksByItselfOnceADayAtMost() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.release = nil
    let updater = rig.updater()
    updater.setAutomatic(true)
    await updater.settle()
    #expect(rig.said == ["latest"])
    #expect(updater.lastChecked == rig.date)
    for (hours, checks) in [(1.0, 1), (23, 1), (24, 2), (25, 2), (48, 3), (-1, 4)] {
        rig.date = Date(timeIntervalSince1970: 1_800_000_000 + hours * 3_600)
        updater.checkIfDue()
        await updater.settle()
        #expect(rig.said.count == checks, "\(hours) hours")
    }
    // Remembered from one launch to the next.
    #expect(rig.updater().lastChecked == rig.date)
    #expect(updater.phase == .idle)
}

@Test @MainActor func aNewerReleaseFoundByItselfIsBroughtUp() async throws {
    let rig = try Rig()
    defer { rig.close() }
    let updater = rig.updater()
    updater.start(library: rig.library) { rig.opened += 1 }
    updater.setAutomatic(true)
    await updater.settle()
    #expect(updater.phase == .offered(.init(release: newer, refusal: nil)))
    #expect(rig.opened == 1)
}

@Test(arguments: ["0.6.0", "0.6.1", "1.0"]) @MainActor
func nothingOlderOrTheSameIsOffered(current: String) async throws {
    let rig = try Rig()
    defer { rig.close() }
    let updater = rig.updater(current: current)
    updater.start(library: rig.library) { rig.opened += 1 }
    updater.setAutomatic(true)
    await updater.settle()
    #expect(updater.phase == .idle)
    updater.check(userInitiated: true)
    await updater.settle()
    #expect(updater.phase == .upToDate(version(current)))
    #expect(rig.opened == 0)
}

@Test @MainActor func aSkippedVersionIsBroughtUpOnlyWhenAskedFor() async throws {
    let rig = try Rig()
    defer { rig.close() }
    let updater = rig.updater()
    updater.check(userInitiated: true)
    await updater.settle()
    updater.skip()
    #expect(updater.phase == .idle)
    let later = rig.updater()
    later.start(library: rig.library) { rig.opened += 1 }
    rig.date += 2 * Updater.day
    later.setAutomatic(true)
    await later.settle()
    #expect(later.phase == .idle)
    #expect(rig.opened == 0)
    later.check(userInitiated: true)
    await later.settle()
    #expect(later.phase == .offered(.init(release: newer, refusal: nil)))
}

@Test @MainActor func onlyAnAskedForCheckSaysThatItFailed() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.failure = .rateLimited
    let updater = rig.updater()
    updater.setAutomatic(true)
    await updater.settle()
    #expect(updater.phase == .idle)
    updater.check(userInitiated: true)
    await updater.settle()
    #expect(updater.phase == .failed(UpdateError.rateLimited.localizedDescription, nil))
    // A copy that does not say its version cannot tell what is newer.
    rig.failure = nil
    let unknown = rig.updater(current: nil)
    unknown.check(userInitiated: true)
    await unknown.settle()
    if case .failed(_, nil) = unknown.phase {} else { Issue.record("\(unknown.phase)") }
    updater.windowClosed()
    #expect(updater.phase == .idle)
}

/// Check, then install what was found.
@MainActor private func install(_ rig: Rig) async -> Updater {
    let updater = rig.updater()
    updater.check(userInitiated: true)
    await updater.settle()
    updater.install(library: rig.library)
    await updater.settle()
    return updater
}

@Test @MainActor func anUpdateIsDownloadedCheckedInstalledAndOpened() async throws {
    let rig = try Rig()
    defer { rig.close() }
    let updater = await install(rig)
    #expect(updater.phase == .installed(newer))
    #expect(rig.said == ["latest", "download", "stage", "install", "relaunch"])
}

@Test @MainActor func aCopyThatCannotBeReplacedIsNotDownloaded() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.refusal = .translocated
    let updater = await install(rig)
    #expect(updater.phase == .offered(.init(release: newer, refusal: .translocated)))
    #expect(rig.said == ["latest"])
}

@Test @MainActor func nothingIsInstalledWhileAMachineRuns() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.processes = [1]
    let updater = await install(rig)
    #expect(updater.phase == .offered(.init(release: newer, refusal: nil)))
    #expect(updater.held == [.processes])
    #expect(rig.said == ["latest"])
}

@Test @MainActor func aMachineStartedDuringTheDownloadStopsTheInstall() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.processes = [0, 1]
    let updater = await install(rig)
    #expect(updater.phase == .offered(.init(release: newer, refusal: nil)))
    #expect(updater.held == [.processes])
    #expect(rig.said == ["latest", "download", "stage"])
    #expect(!exists(rig.folder.appendingPathComponent("staging")))
}

@Test @MainActor func aMachineStartedInTheLastMomentKeepsTheAppOpen() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.processes = [0, 0, 1]
    let updater = await install(rig)
    #expect(updater.phase == .installed(newer))
    #expect(!rig.said.contains("relaunch"))
}

@Test @MainActor func aDownloadThatDoesNotPassIsNotInstalled() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.stageFailure = .wrongDeveloper
    let updater = await install(rig)
    #expect(updater.phase == .failed(UpdateError.wrongDeveloper.localizedDescription,
                                     .init(release: newer, refusal: nil)))
    #expect(rig.said == ["latest", "download", "stage"])
    // And it can be tried again.
    updater.install(library: rig.library)
    await updater.settle()
    #expect(rig.said.filter { $0 == "download" }.count == 2)
}

@Test @MainActor func aReleaseForANewerMacOSOffersItsPage() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.stageFailure = .needsNewerMacOS(version: "0.6.0", needed: "27.0", have: "26.0")
    let updater = await install(rig)
    let refusal = Refusal.needsNewerMacOS(needed: "27.0", have: "26.0")
    #expect(updater.phase == .offered(.init(release: newer, refusal: refusal)))
    // There is nothing to try again.
    updater.install(library: rig.library)
    await updater.settle()
    #expect(rig.said == ["latest", "download", "stage"])
}

@Test @MainActor func aReleaseFoundTooNewForThisMacIsNotBroughtUpAgain() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.stageFailure = .needsNewerMacOS(version: "0.6.0", needed: "99.0", have: "26.0")
    _ = await install(rig)
    let have = AppVersion(ProcessInfo.processInfo.operatingSystemVersion).description
    let offer = Updater.Offer(release: newer, refusal: .needsNewerMacOS(needed: "99.0", have: have))
    // The next day, and after the app has been opened again.
    let later = rig.updater()
    later.start(library: rig.library) { rig.opened += 1 }
    rig.date += 2 * Updater.day
    later.setAutomatic(true)
    await later.settle()
    #expect(later.phase == .idle)
    #expect(rig.opened == 0)
    // Asked for, it says why at once, without downloading it again.
    later.check(userInitiated: true)
    await later.settle()
    #expect(later.phase == .offered(offer))
    later.install(library: rig.library)
    await later.settle()
    #expect(rig.said.filter { $0 == "download" }.count == 1)
}

@Test @MainActor func aMacThatHasSinceBecomeNewEnoughIsOfferedIt() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.stageFailure = .needsNewerMacOS(version: "0.6.0", needed: "11.0", have: "10.0")
    _ = await install(rig)
    let later = rig.updater()
    later.check(userInitiated: true)
    await later.settle()
    #expect(later.phase == .offered(.init(release: newer, refusal: nil)))
}

/// The window can open by itself, under someone's typing: Return must not be a yes to it.
@Test(arguments: ["offered", "not installed", "installed"]) @MainActor
func returnNeitherInstallsNorRelaunches(state: String) async throws {
    let rig = try Rig()
    defer { rig.close() }
    let updater = rig.updater()
    let offer = Updater.Offer(release: newer, refusal: nil)
    updater.pose(state == "offered" ? .offered(offer)
        : state == "installed" ? .installed(newer) : .failed("No.", offer))
    // A window that is never ordered in: nothing shows.
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 520, height: 500), styleMask: [.titled, .closable],
                          backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: UpdateWindow(updater: updater, icon: nil).environment(rig.library))
    defer { window.contentView = nil }
    window.contentView?.layoutSubtreeIfNeeded()
    try await Task.sleep(for: .milliseconds(200))
    let pressed = try #require(NSEvent.keyEvent(
        with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
        context: nil, characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36))
    _ = window.performKeyEquivalent(with: pressed)
    try await Task.sleep(for: .milliseconds(200))
    await updater.settle()
    #expect(rig.said.isEmpty)
    #expect(!window.isVisible)
}

@Test @MainActor func aCheckThatNeverGotToGitHubDoesNotCount() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.failure = .offline("Offline.")
    let updater = rig.updater()
    updater.setAutomatic(true)
    await updater.settle()
    #expect(updater.lastChecked == nil)
    #expect(rig.updater().isDue)
    // One that GitHub answered does, whatever the answer.
    rig.failure = .rateLimited
    let answered = rig.updater()
    answered.checkIfDue()
    await answered.settle()
    #expect(answered.lastChecked == rig.date)
    #expect(!answered.isDue)
}

@Test @MainActor func aDownloadCanBeCancelled() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.downloadForEver = true
    let updater = rig.updater()
    updater.check(userInitiated: true)
    await updater.settle()
    updater.install(library: rig.library)
    while !rig.said.contains("download") { try await Task.sleep(for: .milliseconds(10)) }
    updater.cancel()
    await updater.settle()
    #expect(updater.phase == .offered(.init(release: newer, refusal: nil)))
    #expect(!rig.said.contains("stage"))
    updater.windowClosed()
    #expect(updater.phase == .idle)
}

@Test @MainActor func closingTheWindowEndsWhatItWasShowing() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.downloadForEver = true
    let updater = rig.updater()
    // A window that is never ordered in: nothing shows.
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 520, height: 500), styleMask: [.titled, .closable],
                          backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: UpdateWindow(updater: updater, icon: nil).environment(rig.library))
    window.contentView?.layoutSubtreeIfNeeded()
    updater.check(userInitiated: true)
    await updater.settle()
    updater.install(library: rig.library)
    while !rig.said.contains("download") { try await Task.sleep(for: .milliseconds(10)) }
    window.close()
    await updater.settle()
    #expect(updater.phase == .idle)
    #expect(!rig.said.contains("stage"))
    #expect(!window.isVisible)
    window.contentView = nil
}

// MARK: - Quitting partway

/// An updater asked to quit once its install has got as far as `step`, and what AppKit was then told.
@MainActor private final class Quit {
    let updater: Updater
    var replies: [Bool] = []
    var asked = 0

    init(_ rig: Rig, at step: String) async throws {
        updater = rig.updater()
        updater.check(userInitiated: true)
        await updater.settle()
        updater.install(library: rig.library)
        while !rig.said.contains(step) { try await Task.sleep(for: .milliseconds(10)) }
    }

    func ask(answering answer: NSApplication.TerminateReply = .terminateNow) -> Bool {
        updater.holdQuit(ask: { self.asked += 1; return answer }, reply: { self.replies.append($0) })
    }

    /// Long enough for an answer that was not going to wait.
    func pause() async throws { try await Task.sleep(for: .milliseconds(200)) }

    func answered() async throws {
        await updater.settle()
        try await pause()
    }
}

@Test @MainActor func quittingWaitsForNothingWhenNoInstallIsUnderWay() async throws {
    let rig = try Rig()
    defer { rig.close() }
    let updater = rig.updater()
    let holds = { updater.holdQuit(ask: { .terminateNow }, reply: { _ in Issue.record("replied") }) }
    #expect(!holds())
    updater.check(userInitiated: true)
    #expect(!holds())
    await updater.settle()
    // Nor when it is the updater itself that quits, to open again.
    var held: Bool?
    let installing = rig.updater()
    installing.check(userInitiated: true)
    await installing.settle()
    rig.relaunching = { held = installing.holdQuit(ask: { .terminateNow }, reply: { _ in }) }
    installing.install(library: rig.library)
    await installing.settle()
    #expect(held == false)
}

@Test @MainActor func quittingDuringADownloadStopsItAndClearsUpFirst() async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.downloadForEver = true
    let quit = try await Quit(rig, at: "download")
    #expect(quit.ask())
    #expect(quit.replies.isEmpty)
    try await quit.answered()
    #expect(quit.replies == [true])
    #expect(!rig.said.contains("stage"))
    #expect(rig.workspace.withLock { $0 }.map(exists) == false)
}

@Test @MainActor func quittingWhileTheDownloadIsCheckedWaitsForItsImageToBeLetGo() async throws {
    let rig = try Rig()
    defer { rig.close() }
    let gate = DispatchSemaphore(value: 0)
    rig.stageGate = gate
    let quit = try await Quit(rig, at: "stage")
    #expect(quit.ask())
    // And asked twice, it still waits.
    #expect(quit.ask())
    try await quit.pause()
    #expect(quit.replies.isEmpty && quit.asked == 0)
    gate.signal()
    try await quit.answered()
    #expect(quit.replies == [true] && quit.asked == 1)
    #expect(!rig.said.contains("install"))
    #expect(!exists(rig.folder.appendingPathComponent("staging")))
    #expect(rig.workspace.withLock { $0 }.map(exists) == false)
}

@Test @MainActor func quittingDuringTheSwapSeesItThroughAndDoesNotOpenAgain() async throws {
    let rig = try Rig()
    defer { rig.close() }
    let gate = DispatchSemaphore(value: 0)
    rig.installGate = gate
    let quit = try await Quit(rig, at: "install")
    #expect(quit.ask())
    try await quit.pause()
    #expect(quit.replies.isEmpty)
    gate.signal()
    try await quit.answered()
    #expect(quit.replies == [true])
    #expect(quit.updater.phase == .installed(newer))
    #expect(!rig.said.contains("relaunch"))
    #expect(rig.opened == 0)
}

@Test @MainActor func aSwapThatFailsWhileQuittingKeepsTheAppOpenToSayWhy() async throws {
    let rig = try Rig()
    defer { rig.close() }
    let gate = DispatchSemaphore(value: 0)
    rig.installGate = gate
    rig.installFailure = .notRestored("/somewhere")
    let quit = try await Quit(rig, at: "install")
    #expect(quit.ask())
    gate.signal()
    try await quit.answered()
    #expect(quit.replies == [false] && quit.asked == 0)
    #expect(quit.updater.phase == .failed(UpdateError.notRestored("/somewhere").localizedDescription,
                                          .init(release: newer, refusal: nil)))
}

@Test(arguments: [NSApplication.TerminateReply.terminateCancel, .terminateLater]) @MainActor
func whatQuittingAsksIsStillAsked(answer: NSApplication.TerminateReply) async throws {
    let rig = try Rig()
    defer { rig.close() }
    rig.downloadForEver = true
    let quit = try await Quit(rig, at: "download")
    #expect(quit.ask(answering: answer))
    try await quit.answered()
    // Said later, the answer is whoever said so's to give.
    #expect(quit.asked == 1)
    #expect(quit.replies == (answer == .terminateLater ? [] : [false]))
}

// MARK: - The published release

/// The release published on GitHub, downloaded into a scratch folder beforehand: set NOTVM_UPDATE_DMG to it. What is on
/// it is only checked and copied, never run.
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_UPDATE_DMG"] != nil))
func thePublishedReleasePassesAndReplacesAnOlderCopy() throws {
    let environment = ProcessInfo.processInfo.environment
    let dmg = URL(fileURLWithPath: try #require(environment["NOTVM_UPDATE_DMG"]))
    let team = try #require(CodeSignature.identity(of: dmg)?.team)
    // What GitHub says of the release, when it was saved too.
    if let saved = environment["NOTVM_UPDATE_JSON"] {
        let release = try #require(try Release.read(Data(contentsOf: URL(fileURLWithPath: saved))))
        #expect(try Installer.sha256(of: dmg) == release.sha256)
        #expect(try FileManager.default.attributesOfItem(atPath: dmg.path)[.size] as? Int == release.size)
    }

    // The version its name says, and ones before and after it.
    let name = dmg.deletingPathExtension().lastPathComponent
    let this = try #require(AppVersion(String(name.trimmingPrefix("notvm-"))))
    let (earlier, later) = (version("0.0.1"), version("999.0"))

    let folder = try scratch("published")
    defer { try? FileManager.default.removeItem(at: folder) }
    let wantedCopy = AppExpectation(
        identifier: "dev.ethanda.notvm", team: team, version: this, newerThan: earlier,
        system: AppVersion(ProcessInfo.processInfo.operatingSystemVersion))
    // The older copy stands in an Applications folder of its own.
    let applications = folder.appendingPathComponent("Applications")
    try FileManager.default.createDirectory(at: applications, withIntermediateDirectories: true)
    let installed = try fakeApp(in: applications, version: earlier.description)
    try adHoc(installed)

    func stage(_ wanted: AppExpectation, image: URL = dmg) throws -> UpdateInstallation.Staged {
        let workspace = folder.appendingPathComponent("workspace-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: false,
                                                attributes: [.posixPermissions: 0o700])
        var installation = UpdateInstallation(app: installed, expected: wanted, workspace: workspace)
        installation.dispose = { try? FileManager.default.removeItem(at: $0) }
        return try installation.stage(image)
    }

    // Everything that must turn it down does.
    func refused(_ error: UpdateError, _ change: (inout AppExpectation) -> Void) {
        var wanted = wantedCopy
        change(&wanted)
        #expect(throws: error) { try stage(wanted).discard() }
    }
    refused(.wrongDeveloper) { $0.team = "AAAAAAAAAA" }
    refused(.wrongApp) { $0.identifier = "dev.ethanda.other" }
    refused(.wrongVersion) { $0.version = later }
    refused(.notNewer) { $0.newerThan = this }
    refused(.notNewer) { $0.newerThan = later }
    refused(.needsNewerMacOS(version: this.description, needed: "26.0", have: "15.0")) { $0.system = version("15.0") }

    // An image changed by a byte is turned down before it is mounted.
    let broken = folder.appendingPathComponent("broken.dmg")
    var bytes = try Data(contentsOf: dmg)
    bytes[bytes.count / 2] ^= 0xff
    try bytes.write(to: broken)
    #expect { try stage(wantedCopy, image: broken).discard() } throws: { isInvalidSignature($0) }

    // As it is, it passes: signature, developer, notarization and version.
    let staged = try stage(wantedCopy)
    var another = wantedCopy
    another.team = "AAAAAAAAAA"
    #expect(throws: UpdateError.wrongDeveloper) { try AppCheck.app(staged.app, another) }

    // Changed by a byte, it does not. The copy is changed under a name that does not make it an app.
    let plain = folder.appendingPathComponent("changed")
    try FileManager.default.copyItem(at: staged.app, to: plain)
    let catalog = plain.appendingPathComponent("Contents/Resources/Assets.car")
    var assets = try Data(contentsOf: catalog)
    assets.append(0)
    try assets.write(to: catalog)
    let changed = folder.appendingPathComponent("tampered/notvm.app")
    try FileManager.default.createDirectory(at: changed.deletingLastPathComponent(),
                                            withIntermediateDirectories: true)
    try FileManager.default.moveItem(at: plain, to: changed)
    #expect { try AppCheck.app(changed, wantedCopy) } throws: { isInvalidSignature($0) }

    try staged.install()
    try AppCheck.app(installed, wantedCopy)
    #expect(CodeSignature.identity(of: installed)?.team == team)
    #expect(!exists(staged.folder))
    // Its own signature says what the next one must be, and it takes itself for up to date.
    #expect(Refusal.check(installed, identity: CodeSignature.identity(of: installed)) == nil)
}
