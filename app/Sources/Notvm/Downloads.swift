import Foundation
import Observation

/// Fetches an installer image into the library, checks it, and makes a machine of it.
@MainActor @Observable
final class Downloads {
    enum State: Equatable {
        case finding
        case fetching(Double)
        case checking
        case failed(String)
    }

    private(set) var states: [String: State] = [:]
    private var tasks: [String: Task<Void, Never>] = [:]
    /// The installers being fetched.
    var active: [String] { Array(tasks.keys) }

    func start(_ installer: Installer, into library: Library) {
        guard tasks[installer.id] == nil else { return }
        states[installer.id] = .finding
        tasks[installer.id] = Task {
            defer { tasks[installer.id] = nil }
            do {
                let file = installer.system == .macos
                    ? try await restoreImage(for: installer, with: library.macBinary, into: library.installers)
                    : try await fetch(installer, into: library.installers)
                states[installer.id] = nil
                let name = installer.name.components(separatedBy: " (").first ?? installer.name
                if let id = library.create(name: name, system: installer.system, gigabytes: max(Settings.newDisk, 64), installer: file) {
                    // Show the new machine, unless the user has since gone to look at something else.
                    if library.page == .installers { library.page = .machine(id) }
                }
            } catch {
                // Stopping the transfer surfaces as a URL error, not always as a cancellation.
                if error is CancellationError || (error as? URLError)?.code == .cancelled || Task.isCancelled {
                    states[installer.id] = nil
                } else {
                    states[installer.id] = .failed(error.localizedDescription)
                }
            }
        }
    }

    /// Note how far a download has got, unless word of it arrives after the download is over.
    private func fetched(_ id: String, _ done: Double) {
        guard tasks[id] != nil, states[id] != .checking else { return }
        states[id] = .fetching(done)
    }

    func cancel(_ installer: Installer) {
        tasks[installer.id]?.cancel()
    }

    private func text(_ url: URL) async throws -> String {
        let (data, response) = try await URLSession.shared.data(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw Failure.refused(url.host() ?? "the server") }
        return String(decoding: data, as: UTF8.self)
    }

    private func fetch(_ installer: Installer, into folder: URL) async throws -> URL {
        let listing = try await text(installer.folder)
        guard let name = Installer.newest(in: listing, matching: installer.pattern) else { throw Failure.notListed }
        var wanted: String?
        if let pattern = installer.sums {
            // An installer that has checksums is not taken without one.
            guard let sums = Installer.newest(in: listing, matching: pattern),
                let found = Installer.checksum(of: name, in: try await text(installer.folder.appendingPathComponent(sums)))
            else { throw Failure.notListed }
            wanted = found
        }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let destination = folder.appendingPathComponent(name)
        if FileManager.default.fileExists(atPath: destination.path) {
            if let wanted, try await Task.detached(operation: { try Installer.sha256(of: destination) }).value != wanted {
                try FileManager.default.removeItem(at: destination)
            } else {
                return destination
            }
        }
        let id = installer.id
        let temporary = try await Self.download(installer.folder.appendingPathComponent(name)) { [weak self] done in
            Task { @MainActor in self?.fetched(id, done) }
        }
        defer { try? FileManager.default.removeItem(at: temporary) }
        states[id] = .checking
        if let wanted {
            let actual = try await Task.detached { try Installer.sha256(of: temporary) }.value
            guard actual == wanted else { throw Failure.corrupt }
        }
        try Task.checkCancellation()
        try FileManager.default.moveItem(at: temporary, to: destination)
        return destination
    }

    /// Ask `notvm-mac` where the newest macOS for this Mac is, and fetch it.
    private func restoreImage(for installer: Installer, with program: URL, into folder: URL) async throws -> URL {
        let output: String = await Task.detached {
            let process = Process()
            let pipe = Pipe()
            process.executableURL = program
            process.arguments = ["latest"]
            process.standardOutput = pipe
            process.standardError = FileHandle.nullDevice
            guard (try? process.run()) != nil else { return "" }
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            return String(decoding: data, as: UTF8.self)
        }.value
        guard let url = Installer.restoreImage(in: output) else {
            // The program says why on a line of its own.
            let why = output.split(separator: "\n").last(where: { $0.hasPrefix("notvm: ") })
            throw Failure.noMac(why.map { String($0.dropFirst("notvm: ".count)) } ?? "")
        }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let destination = folder.appendingPathComponent(url.lastPathComponent)
        if FileManager.default.fileExists(atPath: destination.path) { return destination }
        let id = installer.id
        let temporary = try await Self.download(url) { [weak self] done in
            Task { @MainActor in self?.fetched(id, done) }
        }
        defer { try? FileManager.default.removeItem(at: temporary) }
        try Task.checkCancellation()
        try FileManager.default.moveItem(at: temporary, to: destination)
        return destination
    }

    enum Failure: LocalizedError {
        case refused(String), notListed, corrupt, noMac(String)
        var errorDescription: String? {
            switch self {
            case .noMac(let why): String(localized: "Apple did not say where macOS is. \(why)")
            case .refused(let host): String(localized: "\(host) did not answer.")
            case .notListed: String(localized: """
                The image is no longer where it was. Try the distribution's own page.
                """)
            case .corrupt: String(localized: """
                The download did not match its checksum, so it was thrown away. Try again.
                """)
            }
        }
    }

    /// Fetch `url` to a temporary file, telling `progress` how much of it has come.
    nonisolated static func download(_ url: URL, progress: @escaping @Sendable (Double) -> Void) async throws -> URL {
        // A session of its own: the async `download(from:delegate:)` never says how far it has got.
        let fetcher = Fetcher(progress)
        let session = URLSession(configuration: .default, delegate: fetcher, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let task = session.downloadTask(with: url)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                fetcher.continuation = continuation
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
    }

    /// Its callbacks come one at a time, on the session's own queue.
    private final class Fetcher: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
        var continuation: CheckedContinuation<URL, any Error>?
        private var result: Result<URL, any Error>?
        private var told = 0.0
        private let report: @Sendable (Double) -> Void

        init(_ report: @escaping @Sendable (Double) -> Void) { self.report = report }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData _: Int64,
                        totalBytesWritten written: Int64, totalBytesExpectedToWrite total: Int64) {
            guard total > 0 else { return }
            let done = Double(written) / Double(total)
            // Often enough to watch, and no more.
            guard done - told >= 0.005 || done >= 1 else { return }
            told = done
            report(done)
        }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo file: URL) {
            result = Result {
                guard (downloadTask.response as? HTTPURLResponse)?.statusCode == 200 else {
                    throw Failure.refused(downloadTask.originalRequest?.url?.host() ?? "the server")
                }
                // The system's copy goes when this returns, so it is moved to one of ours.
                let kept = FileManager.default.temporaryDirectory
                    .appendingPathComponent("notvm-\(UUID().uuidString).part")
                try FileManager.default.moveItem(at: file, to: kept)
                return kept
            }
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
            if let error { result = .failure(error) }
            continuation?.resume(with: result ?? .failure(URLError(.unknown)))
            continuation = nil
        }
    }
}
