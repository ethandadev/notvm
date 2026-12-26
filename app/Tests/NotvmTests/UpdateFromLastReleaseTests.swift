import AppKit
import Darwin
import Foundation
import Testing
import os

@testable import Notvm

// Whether the last release updates to the next one. scripts/release.sh puts this file into a checkout of the last
// release's tag, so that it is that release's updater that finds, takes and puts in place the new image, and gives it:
//   NOTVM_UPDATE_FROM    the last release's app, as it was published
//   NOTVM_UPDATE_TO      the new disk image, under the name it will be published with
//   NOTVM_UPDATE_ANSWER  what GitHub will say of the new release
// Only copies in a folder of its own are replaced. Neither app is run, and nothing goes over the network.

/// GitHub, as far as the updater sees it: the newest release, and its image from where GitHub keeps files.
private final class GitHub: URLProtocol, @unchecked Sendable {
    static let answer = OSAllocatedUnfairLock(initialState: Data())
    static let image = OSAllocatedUnfairLock(initialState: Data())
    private static let files = URL(string: "https://release-assets.githubusercontent.com/notvm?sig=x")!

    static var configuration: URLSessionConfiguration {
        let configuration = URLSessionConfiguration.anonymous
        configuration.protocolClasses = [GitHub.self]
        return configuration
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let url = request.url!
        func respond(_ status: Int, _ headers: [String: String] = [:]) -> HTTPURLResponse {
            HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers)!
        }
        if url.host() == "github.com" {
            client?.urlProtocol(self, wasRedirectedTo: URLRequest(url: Self.files),
                                redirectResponse: respond(302, ["Location": Self.files.absoluteString]))
            client?.urlProtocol(self, didFailWithError: URLError(.cancelled))
            return
        }
        let body = (url == UpdateAddresses.latest ? Self.answer : Self.image).withLock { $0 }
        client?.urlProtocol(self, didReceive: respond(200, ["Content-Length": "\(body.count)"]),
                            cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }
}

/// A process of `program` that never gets to run: it is there, from that file, and does nothing.
private func suspended(_ program: URL) throws -> pid_t {
    var attributes: posix_spawnattr_t?
    posix_spawnattr_init(&attributes)
    defer { posix_spawnattr_destroy(&attributes) }
    posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_START_SUSPENDED))
    var pid: pid_t = 0
    var arguments: [UnsafeMutablePointer<CChar>?] = [strdup(program.path), nil]
    defer { free(arguments[0]) }
    try #require(posix_spawn(&pid, program.path, nil, &attributes, &arguments, nil) == 0)
    return pid
}

private func end(_ pid: pid_t) {
    kill(pid, SIGKILL)
    var status: Int32 = 0
    waitpid(pid, &status, 0)
}

@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_UPDATE_FROM"] != nil))
@MainActor func theLastReleaseUpdatesToTheNextOne() async throws {
    let environment = ProcessInfo.processInfo.environment
    let from = URL(fileURLWithPath: try #require(environment["NOTVM_UPDATE_FROM"]))
    let dmg = URL(fileURLWithPath: try #require(environment["NOTVM_UPDATE_TO"]))
    let answer = try Data(contentsOf: URL(fileURLWithPath: try #require(environment["NOTVM_UPDATE_ANSWER"])))
    let image = try Data(contentsOf: dmg)
    GitHub.answer.withLock { $0 = answer }
    GitHub.image.withLock { $0 = image }

    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("notvm-from-\(UUID().uuidString)")
    let applications = folder.appendingPathComponent("Applications")
    try FileManager.default.createDirectory(at: applications, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let app = applications.appendingPathComponent("notvm.app")
    try FileManager.default.copyItem(at: from, to: app)
    // Another, for a machine to run from. Once a program of an app has run, macOS lets only its own developer's programs
    // change that app: notvm itself may, and this test may not, so nothing is ever run from the copy that is replaced.
    let used = folder.appendingPathComponent("Used/notvm.app")
    try FileManager.default.createDirectory(at: used.deletingLastPathComponent(), withIntermediateDirectories: true)
    try FileManager.default.copyItem(at: from, to: used)

    func installedVersion() -> AppVersion? {
        let info = NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist"))
        return (info?["CFBundleShortVersionString"] as? String).flatMap(AppVersion.init)
    }
    // Who the running copy is, from its own signature, as the app asks of itself.
    let me = try #require(CodeSignature.identity(of: app))
    let (identifier, team) = (try #require(me.identifier), try #require(me.team))
    let old = try #require(installedVersion())
    let new = try #require(try Release.read(answer)).version
    #expect(new > old)

    let relaunched = OSAllocatedUnfairLock(initialState: 0)
    let services = Updater.Services(
        latest: { try await ReleaseFeed(configuration: { GitHub.configuration }).latest() },
        refusal: { Refusal.check(app, identity: me) },
        download: { try await ImageDownload(configuration: { GitHub.configuration }).fetch($0, into: $1, progress: $2) },
        stage: { release, image, workspace in
            let expected = AppExpectation(
                identifier: identifier, team: team, version: release.version, newerThan: old,
                system: AppVersion(ProcessInfo.processInfo.operatingSystemVersion))
            var installation = UpdateInstallation(app: app, expected: expected, workspace: workspace)
            // Not the user's Trash.
            installation.dispose = { try? FileManager.default.removeItem(at: $0) }
            return try installation.stage(image)
        },
        install: { try $0.install() },
        processes: { AppProcesses.inside(used).count },
        relaunch: { relaunched.withLock { $0 += 1 } })
    setenv("NOTVM_LIBRARY", folder.appendingPathComponent("library").path, 1)
    let library = Library()
    let store = try #require(UserDefaults(suiteName: folder.appendingPathComponent("preferences").path))
    let updater = Updater(services: services, store: store, current: old)

    // It is found and offered.
    updater.check(userInitiated: true)
    await updater.settle()
    guard case .offered(let offer) = updater.phase else {
        Issue.record("not offered: \(updater.phase)")
        return
    }
    #expect(offer.release.version == new)
    #expect(offer.refusal == nil)
    #expect(offer.release.image.lastPathComponent == dmg.lastPathComponent)
    #expect(offer.release.sha256 != nil)
    #expect(!ReleaseNotes.blocks(offer.release.notes).isEmpty)

    // Not while a machine started from this copy runs.
    let machine = try suspended(used.appendingPathComponent("Contents/Helpers/notvm"))
    updater.install(library: library)
    #expect(updater.held == [.processes])
    #expect(installedVersion() == old)
    end(machine)

    // Then it is downloaded, checked, and put where the old copy is.
    updater.install(library: library)
    await updater.settle()
    #expect(updater.phase == .installed(offer.release), "\(updater.phase)")
    #expect(relaunched.withLock { $0 } == 1)
    #expect(installedVersion() == new)
    // What is there now is whole, the same developer's, notarized, and can be updated in its turn.
    try AppCheck.app(app, AppExpectation(
        identifier: identifier, team: team, version: new, newerThan: old,
        system: AppVersion(ProcessInfo.processInfo.operatingSystemVersion)))
    #expect(Refusal.check(app, identity: CodeSignature.identity(of: app)) == nil)
    #expect(try FileManager.default.contentsOfDirectory(atPath: applications.path) == ["notvm.app"])
}
