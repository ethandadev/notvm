import Foundation

// The app updates itself, with nothing of anyone else's: it asks GitHub for the newest release, fetches its disk image,
// checks that what is on it is notvm, signed by whoever signed this copy and notarized by Apple, and swaps it in. This
// file is what goes over the network: only https, only GitHub, and nothing about this Mac in any request.

/// A version of notvm as tags and Info.plists write it: whole numbers with dots between them, compared as numbers, so
/// that 0.10.0 is newer than 0.9.1, and 0.5 is 0.5.0.
struct AppVersion: Comparable, CustomStringConvertible, Sendable {
    private let parts: [Int]
    /// As written, without a tag's `v`.
    let description: String

    /// Nil for anything else, such as a version with words in it.
    init?(_ text: String) {
        let plain = text.hasPrefix("v") ? String(text.dropFirst()) : text
        let words = plain.split(separator: ".", omittingEmptySubsequences: false)
        let numbers = words.compactMap { word in
            word.count <= 9 && word.allSatisfy { $0.isASCII && $0.isNumber } ? Int(word) : nil
        }
        guard words.count <= 6, numbers.count == words.count else { return nil }
        parts = numbers
        description = plain
    }

    init(_ system: OperatingSystemVersion) {
        parts = [system.majorVersion, system.minorVersion, system.patchVersion]
        let shown = system.patchVersion == 0 ? Array(parts.prefix(2)) : parts
        description = shown.map(String.init).joined(separator: ".")
    }

    /// Without the zeros at the end, which say nothing.
    private var significant: ArraySlice<Int> { parts[..<(parts.lastIndex { $0 != 0 }.map { $0 + 1 } ?? 0)] }

    static func == (a: AppVersion, b: AppVersion) -> Bool { a.significant == b.significant }

    static func < (a: AppVersion, b: AppVersion) -> Bool { a.significant.lexicographicallyPrecedes(b.significant) }
}

/// A release of notvm on GitHub, as far as the updater needs it.
struct Release: Equatable, Sendable {
    let version: AppVersion
    /// What its page says of it, in markdown.
    let notes: String
    let page: URL
    /// The disk image, `notvm-<version>.dmg`: where it is, its size in bytes and, when GitHub says, its SHA-256.
    let image: URL
    let size: Int
    var sha256: String?
    var published: Date?

    /// The largest disk image taken: many times what notvm's is, and no more.
    static let largest = 1 << 30

    private struct Answer: Decodable {
        struct Asset: Decodable {
            let name: String
            let size: Int
            let state: String?
            let digest: String?
            let browser_download_url: String
        }

        let tag_name: String
        let draft: Bool?
        let prerelease: Bool?
        let body: String?
        let html_url: String?
        let published_at: String?
        let assets: [Asset]?
    }

    /// The release in GitHub's answer to `releases/latest`. Nil for a draft or a prerelease, which are never offered.
    static func read(_ data: Data) throws -> Release? {
        guard let answer = try? JSONDecoder().decode(Answer.self, from: data) else { throw UpdateError.badAnswer }
        if answer.draft == true || answer.prerelease == true { return nil }
        guard let version = AppVersion(answer.tag_name) else { throw UpdateError.badAnswer }
        let name = "notvm-\(version).dmg"
        guard let asset = answer.assets?.first(where: { $0.name == name && ($0.state ?? "uploaded") == "uploaded" }) else {
            throw UpdateError.noImage
        }
        guard let image = URL(string: asset.browser_download_url), UpdateAddresses.isAsset(image),
              (1...largest).contains(asset.size) else { throw UpdateError.badAnswer }
        let page = answer.html_url.flatMap(URL.init(string:)).flatMap { UpdateAddresses.isPage($0) ? $0 : nil }
        let digest = asset.digest.flatMap { $0.hasPrefix("sha256:") ? $0.dropFirst(7).lowercased() : nil }
        return Release(
            version: version, notes: answer.body ?? "", page: page ?? UpdateAddresses.releases, image: image,
            size: asset.size, sha256: digest.flatMap { $0.count == 64 && $0.allSatisfy(\.isHexDigit) ? $0 : nil },
            published: answer.published_at.flatMap { try? Date($0, strategy: .iso8601) })
    }
}

/// Where the updater may go.
enum UpdateAddresses {
    private static let repository = "ethandadev/notvm"
    /// What a check asks, and most often all that it asks.
    static let latest = URL(string: "https://api.github.com/repos/\(repository)/releases/latest")!
    /// Where the newest release can be downloaded by hand. GitHub sends this on to that release's own page.
    static let releases = URL(string: "https://github.com/\(repository)/releases/latest")!

    /// Over https, to a host that passes, with no name or password in the address and no other port.
    private static func isSecure(_ url: URL, to host: (String) -> Bool) -> Bool {
        url.scheme?.lowercased() == "https" && url.user() == nil && url.password() == nil && (url.port ?? 443) == 443
            && url.host().map { host($0.lowercased()) } == true && !url.pathComponents.contains("..")
    }

    /// Where the check may be sent on to.
    static func mayAsk(_ url: URL) -> Bool {
        isSecure(url) { $0 == "api.github.com" }
    }

    /// Where a download may come from, the addresses it is sent on to included: GitHub and where it keeps its files.
    static func mayDownload(_ url: URL) -> Bool {
        isSecure(url) { $0 == "github.com" || $0 == "githubusercontent.com" || $0.hasSuffix(".githubusercontent.com") }
    }

    /// A file of one of this project's releases.
    static func isAsset(_ url: URL) -> Bool {
        isSecure(url) { $0 == "github.com" } && url.path().hasPrefix("/\(repository)/releases/download/")
    }

    /// The tag of a release of this project, from the address of its page.
    static func tag(ofPage url: URL) -> String? {
        let folder = "/\(repository)/releases/tag/"
        guard isPage(url), url.path().hasPrefix(folder) else { return nil }
        return String(url.path().dropFirst(folder.count))
    }

    /// Where the image of a release is, by the tag that `version` was read from.
    static func image(tag: String, version: AppVersion) -> URL {
        URL(string: "https://github.com/\(repository)/releases/download/\(tag)/notvm-\(version).dmg")!
    }

    /// A page about this project's releases.
    static func isPage(_ url: URL) -> Bool {
        isSecure(url) { $0 == "github.com" } && url.path().hasPrefix("/\(repository)/releases/")
    }
}

/// What can go wrong with an update, in the words the update window shows.
enum UpdateError: LocalizedError, Equatable {
    case offline(String), rateLimited, noRelease, badAnswer, noImage
    case insecure, wrongSize, damaged, downloadFailed(String), image(String)
    case noApp, unsigned, invalidSignature(String), notDeveloperID, wrongDeveloper, wrongApp, notNotarized
    case wrongVersion, notNewer, needsNewerMacOS(version: String, needed: String, have: String)
    case cannotInstall(String), notRestored(String)

    var errorDescription: String? {
        switch self {
        case .offline(let why): String(localized: "Could not reach GitHub. \(why) Check the internet connection, then try again.")
        case .rateLimited: String(localized: "GitHub is not answering more requests from this network for now. Try again later.")
        case .noRelease: String(localized: "There is no release of notvm to compare with.")
        case .badAnswer: String(localized: "GitHub’s answer about the newest release could not be read.")
        case .noImage: String(localized: "The newest release has no disk image to install from.")
        case .insecure: String(localized: "GitHub sent the request somewhere else, so it was stopped.")
        case .wrongSize: String(localized: "The download is not the size the release says. Try again.")
        case .damaged: String(localized: "The download does not match the release’s checksum. Try again.")
        case .downloadFailed(let why): String(localized: "The download failed. \(why)")
        case .image(let why): String(localized: "The disk image could not be opened. \(why)")
        case .noApp: String(localized: "The disk image does not hold notvm, so nothing was installed.")
        case .unsigned: String(localized: "The download is not signed, so it was not installed.")
        case .invalidSignature(let why): String(localized: "The download’s signature does not hold, so it was not installed. \(why)")
        case .notDeveloperID: String(localized: "The download is not signed with a Developer ID, so it was not installed.")
        case .wrongDeveloper: String(localized: "The download is signed by a different developer, so it was not installed.")
        case .wrongApp: String(localized: "The download is a different app, so it was not installed.")
        case .notNotarized: String(localized: "macOS does not accept the download as notarized by Apple, so it was not installed.")
        case .wrongVersion: String(localized: "The download is a different version from the release, so it was not installed.")
        case .notNewer: String(localized: "The download is not newer than this copy, so it was not installed.")
        case .needsNewerMacOS(let version, let needed, let have):
            String(localized: "notvm \(version) needs macOS \(needed) or newer, and this Mac has macOS \(have).")
        case .cannotInstall(let why): String(localized: "notvm could not be replaced, and is as it was. \(why)")
        case .notRestored(let path):
            String(localized: "notvm could not be replaced, and the old copy could not be put back. It is at \(path).")
        }
    }
}

extension URLSessionConfiguration {
    /// Nothing kept, and nothing sent beyond the request itself: no cookies, no cache, no saved passwords.
    static var anonymous: URLSessionConfiguration {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.httpCookieAcceptPolicy = .never
        configuration.urlCache = nil
        configuration.urlCredentialStorage = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        return configuration
    }
}

extension URLRequest {
    /// A request that says nothing of who makes it. GitHub wants a name for that, and is told only the app's; without
    /// these, the Mac's languages and the versions of notvm and macOS would go too.
    static func anonymous(_ url: URL, accept: String) -> URLRequest {
        var request = URLRequest(url: url, timeoutInterval: 30)
        request.setValue("notvm", forHTTPHeaderField: "User-Agent")
        request.setValue("en", forHTTPHeaderField: "Accept-Language")
        request.setValue(accept, forHTTPHeaderField: "Accept")
        return request
    }
}

/// Asks GitHub for the newest release.
struct ReleaseFeed: Sendable {
    var configuration: @Sendable () -> URLSessionConfiguration = { .anonymous }

    static var request: URLRequest { .anonymous(UpdateAddresses.latest, accept: "application/vnd.github+json") }

    /// Nil for a release that is never offered.
    func latest() async throws -> Release? {
        let redirects = Redirects(allowing: { UpdateAddresses.mayAsk($0) })
        let session = URLSession(configuration: configuration(), delegate: redirects, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let data: Data, response: URLResponse
        do {
            (data, response) = try await session.data(for: Self.request)
        } catch let error as URLError {
            // A redirect that was turned down can end the request with an error of its own.
            if redirects.refused { throw UpdateError.insecure }
            if error.code == .cancelled { throw CancellationError() }
            throw UpdateError.offline(error.localizedDescription)
        }
        guard let answer = response as? HTTPURLResponse else { throw UpdateError.badAnswer }
        guard !redirects.refused, answer.url.map(UpdateAddresses.mayAsk) == true else { throw UpdateError.insecure }
        switch answer.statusCode {
        case 200 where data.count <= 4_000_000: return try Release.read(data)
        case 404: throw UpdateError.noRelease
        case 403, 429:
            do {
                return try await latestByPages()
            } catch {
                throw error is CancellationError ? error : UpdateError.rateLimited
            }
        default: throw UpdateError.badAnswer
        }
    }

    /// The newest release by what GitHub's pages answer, for when its interface answers no more. It allows each address
    /// 60 requests an hour, and everybody behind a VPN shares one; the pages have no such limit. They tell the version, and
    /// the image and its size, but not its checksum or the notes. Who made the image is checked once it is here, as always.
    private func latestByPages() async throws -> Release {
        let (_, sentOnTo) = try await headers(of: UpdateAddresses.releases) { _ in false }
        guard let page = sentOnTo, let tag = UpdateAddresses.tag(ofPage: page), let version = AppVersion(tag) else {
            throw UpdateError.badAnswer
        }
        let image = UpdateAddresses.image(tag: tag, version: version)
        let (answer, _) = try await headers(of: image) { UpdateAddresses.mayDownload($0) }
        guard let answer, answer.statusCode == 200, answer.url.map(UpdateAddresses.mayDownload) == true,
              let size = answer.value(forHTTPHeaderField: "Content-Length").flatMap(Int.init),
              (1...Release.largest).contains(size) else { throw UpdateError.noImage }
        let notes = String(localized: "What is new is on [the release’s page](\(page.absoluteString)).")
        return Release(version: version, notes: notes, page: page, image: image, size: size)
    }

    /// What is answered for an address without its contents, and where it would have been sent on to but may not go.
    private func headers(
        of url: URL, following allowed: @escaping @Sendable (URL) -> Bool
    ) async throws -> (answer: HTTPURLResponse?, stoppedBefore: URL?) {
        let redirects = Redirects(allowing: allowed)
        let session = URLSession(configuration: configuration(), delegate: redirects, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        var request = URLRequest.anonymous(url, accept: "*/*")
        request.httpMethod = "HEAD"
        do {
            let (_, response) = try await session.data(for: request)
            return (response as? HTTPURLResponse, redirects.stoppedBefore)
        } catch {
            try Task.checkCancellation()
            guard redirects.refused else { throw error }
            return (nil, redirects.stoppedBefore)
        }
    }
}

/// Follows a redirect only where it may go. Its callbacks come one at a time, before the request's end is told.
private class Redirects: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let allowed: @Sendable (URL) -> Bool
    private(set) var refused = false
    /// Where the refused one led.
    private(set) var stoppedBefore: URL?

    init(allowing allowed: @escaping @Sendable (URL) -> Bool) { self.allowed = allowed }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        if request.url.map(allowed) == true {
            completionHandler(request)
        } else {
            refused = true
            stoppedBefore = request.url
            completionHandler(nil)
        }
    }
}

/// Fetches a release's disk image, only from GitHub, and checks that it is whole. Who made it is checked afterwards.
struct ImageDownload: Sendable {
    var configuration: @Sendable () -> URLSessionConfiguration = { .anonymous }

    /// Fetch into `folder`, telling `progress` how much of it has come.
    func fetch(_ release: Release, into folder: URL, progress: @escaping @Sendable (Double) -> Void) async throws -> URL {
        guard UpdateAddresses.mayDownload(release.image) else { throw UpdateError.insecure }
        let file = folder.appendingPathComponent("update.dmg")
        let fetcher = Fetcher(size: release.size, into: file, progress: progress)
        let session = URLSession(configuration: configuration(), delegate: fetcher, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let task = session.downloadTask(with: .anonymous(release.image, accept: "application/octet-stream"))
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                fetcher.wait(continuation)
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
        try Task.checkCancellation()
        let size = try FileManager.default.attributesOfItem(atPath: file.path)[.size] as? Int
        guard size == release.size else { throw UpdateError.wrongSize }
        if let wanted = release.sha256 {
            guard try Installer.sha256(of: file) == wanted else { throw UpdateError.damaged }
        }
        return file
    }

    private final class Fetcher: Redirects, URLSessionDownloadDelegate, @unchecked Sendable {
        private let size: Int
        private let file: URL
        private let report: @Sendable (Double) -> Void
        private var told = 0.0
        private var tooLarge = false
        private var kept: (any Error)?
        private var moved = false
        private let lock = NSLock()
        private var continuation: CheckedContinuation<Void, any Error>?
        private var result: Result<Void, any Error>?

        init(size: Int, into file: URL, progress: @escaping @Sendable (Double) -> Void) {
            (self.size, self.file, report) = (size, file, progress)
            super.init(allowing: { UpdateAddresses.mayDownload($0) })
        }

        /// The end may be told before it is waited for, when the download is cancelled as it starts.
        func wait(_ continuation: CheckedContinuation<Void, any Error>) {
            lock.withLock {
                if let result { continuation.resume(with: result) } else { self.continuation = continuation }
            }
        }

        private func finish(_ result: Result<Void, any Error>) {
            lock.withLock {
                guard self.result == nil else { return }
                self.result = result
                continuation?.resume(with: result)
                continuation = nil
            }
        }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData _: Int64,
                        totalBytesWritten written: Int64, totalBytesExpectedToWrite _: Int64) {
            // More than the release says is not the release, and is not waited out.
            if written > size {
                tooLarge = true
                downloadTask.cancel()
                return
            }
            let done = Double(written) / Double(size)
            guard done - told >= 0.005 || done >= 1 else { return }
            told = done
            report(done)
        }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {
            guard !refused, let answer = downloadTask.response as? HTTPURLResponse, answer.statusCode == 200,
                  answer.url.map(UpdateAddresses.mayDownload) == true else { return }
            // The system's copy goes when this returns.
            do {
                try FileManager.default.moveItem(at: location, to: file)
                moved = true
            } catch {
                kept = error
            }
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
            if refused {
                finish(.failure(UpdateError.insecure))
            } else if tooLarge {
                finish(.failure(UpdateError.wrongSize))
            } else if (error as? URLError)?.code == .cancelled {
                finish(.failure(CancellationError()))
            } else if let problem = error ?? kept {
                finish(.failure(UpdateError.downloadFailed(problem.localizedDescription)))
            } else if moved {
                finish(.success(()))
            } else {
                let status = (task.response as? HTTPURLResponse)?.statusCode ?? 0
                finish(.failure(UpdateError.downloadFailed(String(localized: "GitHub answered with error \(status)."))))
            }
        }
    }
}
