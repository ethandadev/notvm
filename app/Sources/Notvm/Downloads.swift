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

    func start(_ installer: Installer, into library: Library) {
        guard tasks[installer.id] == nil else { return }
        states[installer.id] = .finding
        tasks[installer.id] = Task {
            defer { tasks[installer.id] = nil }
            do {
                let file = try await fetch(installer, into: library.installers)
                states[installer.id] = nil
                let name = installer.name.components(separatedBy: " (").first ?? installer.name
                if let id = library.create(name: name, system: installer.system, gigabytes: 64, installer: file) {
                    library.page = .machine(id)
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
            Task { @MainActor in self?.states[id] = .fetching(done) }
        }
        states[id] = .checking
        if let wanted {
            let actual = try await Task.detached { try Installer.sha256(of: temporary) }.value
            guard actual == wanted else {
                try? FileManager.default.removeItem(at: temporary)
                throw Failure.corrupt
            }
        }
        try FileManager.default.moveItem(at: temporary, to: destination)
        return destination
    }

    enum Failure: LocalizedError {
        case refused(String), notListed, corrupt
        var errorDescription: String? {
            switch self {
            case .refused(let host): "\(host) did not answer."
            case .notListed: "The image is no longer where it was. Try the distribution's own page."
            case .corrupt: "The download did not match its checksum, so it was thrown away. Try again."
            }
        }
    }

    private static func download(_ url: URL, progress: @escaping @Sendable (Double) -> Void) async throws -> URL {
        let (file, response) = try await URLSession.shared.download(from: url, delegate: Reporter(progress))
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            try? FileManager.default.removeItem(at: file)
            throw Failure.refused(url.host() ?? "the server")
        }
        // The system's copy goes when the call ends, so it is moved to one of ours.
        let kept = FileManager.default.temporaryDirectory.appendingPathComponent("notvm-\(UUID().uuidString).part")
        try FileManager.default.moveItem(at: file, to: kept)
        return kept
    }

    private final class Reporter: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
        let report: @Sendable (Double) -> Void
        init(_ report: @escaping @Sendable (Double) -> Void) { self.report = report }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData _: Int64,
                        totalBytesWritten written: Int64, totalBytesExpectedToWrite total: Int64) {
            if total > 0 { report(Double(written) / Double(total)) }
        }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo _: URL) {}
    }
}

private extension Optional {
    func asyncMap<T>(_ transform: (Wrapped) async throws -> T) async rethrows -> T? {
        if let self { return try await transform(self) }
        return nil
    }
}
