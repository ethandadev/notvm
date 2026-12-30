import Foundation
import Observation

/// Fetches an installer image into the library, checks it, makes a machine of it and starts the installer. Nothing
/// large is fetched until the user has been shown how large it is and said yes.
@MainActor @Observable
final class Downloads {
    /// What the server has, found before anything large is asked for.
    struct Offer: Equatable {
        /// The image's file name.
        let file: String
        let url: URL
        /// Its published checksum, which only Apple's restore images are without.
        let checksum: Installer.Checksum?
        /// Its size, if the server says.
        let bytes: Int64?
        /// Fetched before, and still here.
        let kept: Bool
        /// The signature the image has to carry, where its makers sign the image itself.
        var seal: Signatures.Seal? = nil

        var size: String? { bytes.map { $0.formatted(.byteCount(style: .file)) } }
    }

    enum State: Equatable {
        case finding
        /// Waiting for the user to say yes.
        case offered(Offer)
        case fetching(DownloadProgress)
        case checking
        case failed(String)
    }

    private(set) var states: [String: State] = [:] {
        didSet {
            stayAwake(states.values.contains(where: Self.isTransfer))
            summarize()
        }
    }
    /// What was said yes to and is not yet a machine, by installer: these show wherever downloads do.
    private(set) var asked: [String: Request] = [:]
    /// All that is coming in, together. It changes only when a whole percent does, or what is coming in.
    private(set) var overall: Overall?
    /// Draws the bar on the Dock icon, or takes it away; tests keep theirs off it.
    @ObservationIgnored var showInDock: @MainActor (Double?) -> Void = { DockPicture.shared.download($0) }
    /// Held while an image is coming in or being checked, so that the Mac does not fall asleep in the middle of it.
    /// Whatever the setting for machines says: the person asked for this file.
    @ObservationIgnored private(set) var awake: NSObjectProtocol?
    private var tasks: [String: Task<Void, Never>] = [:]
    /// Which run of each is the one that counts: one called off may still be working, and says nothing more.
    @ObservationIgnored private var runs: [String: UUID] = [:]
    @ObservationIgnored private var rates: [String: TransferRate] = [:]
    /// The installers being looked for or fetched.
    var active: [String] { Array(tasks.keys) }
    /// Whether what an address says can be believed: the checksums are only worth as much as the way they came.
    @ObservationIgnored var trusts: (URL) -> Bool = { $0.scheme == "https" }

    /// Whether `state` is work that sleep would break off. Looking up, and waiting for a yes, are not.
    nonisolated private static func isTransfer(_ state: State) -> Bool {
        switch state {
        case .fetching, .checking: true
        case .finding, .offered, .failed: false
        }
    }

    /// A download the person asked for.
    struct Request: Equatable {
        let installer: Installer
        var name: String?
        var gigabytes: Int?
        /// The image and size that were offered.
        let file: String
        let bytes: Int64?
        /// What an installer that installs itself is to be told.
        var answers: DebianAnswers? = nil
        /// For a disk that is to be encrypted. Here only, in memory, until the disk is made.
        var lock: DiskLock? = nil
    }

    /// A download as All Machines shows it.
    struct Card: Identifiable, Equatable {
        let installer: Installer
        let state: State
        var id: String { installer.id }
    }

    /// The downloads under way or gone wrong, in the order of their names.
    var cards: [Card] {
        asked.values.compactMap { request in
            switch states[request.installer.id] {
            case nil, .offered: nil
            case let state?: Card(installer: request.installer, state: state)
            }
        }.sorted { $0.id < $1.id }
    }

    /// Two sizes together, or the largest there is: what a server says of a size may be anything.
    nonisolated static func adding(_ one: Int64, _ other: Int64) -> Int64 {
        let (sum, over) = one.addingReportingOverflow(other)
        return over ? .max : sum
    }

    private func summarize() {
        let coming = states.filter { Self.isTransfer($0.value) }
        var (done, total) = (Int64(0), Int64(0))
        for (id, state) in coming {
            if case .fetching(let progress) = state, let size = progress.total {
                (done, total) = (Self.adding(done, min(progress.done, size)), Self.adding(total, size))
            } else if state == .checking, let size = asked[id]?.bytes {
                (done, total) = (Self.adding(done, size), Self.adding(total, size))
            }
        }
        let now = coming.isEmpty ? nil : Overall(
            names: coming.keys.sorted().map { asked[$0]?.installer.shortName ?? $0 },
            percent: total > 0 ? Int(Double(done) / Double(total) * 100) : nil,
            checking: coming.values.allSatisfy { $0 == .checking })
        guard now != overall else { return }
        overall = now
        showInDock(now.map { Double($0.percent ?? 0) / 100 })
    }

    private func stayAwake(_ wanted: Bool) {
        if wanted, awake == nil {
            awake = ProcessInfo.processInfo.beginActivity(
                options: .idleSystemSleepDisabled, reason: "An installer is downloading")
        } else if !wanted, let activity = awake {
            ProcessInfo.processInfo.endActivity(activity)
            awake = nil
        }
    }

    /// What is said while a fetched image of `installer` is checked. Without a published checksum nothing shows it to be
    /// genuine, only that all of it came.
    nonisolated static func checkingWords(_ installer: Installer) -> String {
        installer.sums == nil ? String(localized: "Checking that the download is complete")
            : String(localized: "Checking that the download is complete and genuine")
    }

    /// What is said of an offered image of `installer`: what will show that it is its makers' own.
    func trustWords(_ installer: Installer) -> String {
        if installer.system == .macos {
            return String(localized: """
                Apple publishes no signature or checksum for this download. The macOS installer checks it.
                """)
        }
        return signedBy(installer) == nil
            ? String(localized: "Its makers publish no signature for this download. Only its checksum is checked.")
            : String(localized: "Its makers’ signature is checked.")
    }

    /// What the Mac has free where the library is, as last measured. Nil when it has not been, or cannot be.
    private(set) var macFree: Int64?
    /// Asks the Mac; tests answer for it.
    @ObservationIgnored var freeBytes: @MainActor (Library) -> Int64? = { DiskVolume.holding($0.folder).free }

    /// Look again at what the Mac has free, which the person may have changed since.
    func measure(_ library: Library) {
        let free = freeBytes(library)
        if free != macFree { macFree = free }
    }

    /// How much room is still missing for `offer`, or nil when it may be fetched.
    func shortfall(of offer: Offer, for installer: Installer) -> Int64? {
        DownloadRoom.shortfall(bytes: offer.bytes, kept: offer.kept, macos: installer.system == .macos, free: macFree)
    }

    /// Stands in for asking the distributors what they have; tests answer for them.
    @ObservationIgnored var lookUp: (@MainActor (Installer) async throws -> Offer)?

    /// Where a download says that it ended; tests give it their own.
    @ObservationIgnored var notices = Notices.shared

    /// Set for pictures of the app: nothing is looked for or fetched.
    @ObservationIgnored var stillLife = false

    /// Show `installer` as `state`, for a picture of the app. `begun` says a failure is of a download, not of the
    /// looking up.
    func pose(_ installer: Installer, _ state: State?, begun: Bool = false) {
        stillLife = true
        var size: Int64?
        if case .fetching(let progress) = state { size = progress.total }
        if state.map(Self.isTransfer) == true || (begun && state != nil) {
            asked[installer.id] = Request(installer: installer, file: "", bytes: size ?? asked[installer.id]?.bytes)
        } else {
            asked[installer.id] = nil
        }
        states[installer.id] = state
    }

    /// Find the newest image and how large it is. Nothing of the image is fetched.
    func find(_ installer: Installer, into library: Library) {
        guard tasks[installer.id] == nil, !stillLife else { return }
        asked[installer.id] = nil
        run(installer, .finding) { [self] in
            let found = try await offer(installer, with: library.macBinary, into: library.installers)
            try Task.checkCancellation()
            measure(library)
            states[installer.id] = .offered(found)
        }
    }

    /// Fetch what `find` offered, make a machine with a disk of `gigabytes` and start its installer. False if that was
    /// not begun.
    @discardableResult
    func download(
        _ installer: Installer, into library: Library, name: String? = nil, gigabytes: Int? = nil,
        answers: DebianAnswers? = nil, lock: DiskLock? = nil
    ) -> Bool {
        guard tasks[installer.id] == nil, !stillLife, case .offered(let offer) = states[installer.id] else {
            return false
        }
        // The room may have gone since it was offered; the offer then says so.
        measure(library)
        guard shortfall(of: offer, for: installer) == nil else { return false }
        // A disk that could not be made once the image has taken its own room is said before anything is fetched.
        let disk = gigabytes ?? (installer.system == .macos ? 64 : 16)
        let image = offer.kept ? 0 : max(0, offer.bytes ?? 0)
        if let why = library.diskVolume.refusal(disk, needing: Self.adding(Int64(clamping: disk) << 30, image)) {
            library.problem = why
            return false
        }
        asked[installer.id] = Request(installer: installer, name: name, gigabytes: gigabytes, file: offer.file,
                                      bytes: offer.bytes, answers: answers, lock: lock)
        run(installer, Self.first(of: offer), in: library) { [self] in
            try await bring(offer, of: installer, into: library)
        }
        return true
    }

    private static func first(of offer: Offer) -> State {
        offer.kept ? .checking : .fetching(DownloadProgress(total: offer.bytes))
    }

    /// Fetch and check the image that was asked for, and make its machine.
    private func bring(_ offer: Offer, of installer: Installer, into library: Library) async throws {
        let file = try await fetch(offer, of: installer, into: library.installers)
        // Cancel may have been pressed while a kept image was being checked, which nothing else looks at.
        try Task.checkCancellation()
        let request = asked.removeValue(forKey: installer.id)
        states[installer.id] = nil
        // At least 64 GB, which takes no room with sparse files; without them, only macOS has to have that much.
        let usual = library.newDiskGigabytes
        let size = request?.gigabytes
            ?? (installer.system == .macos || library.diskVolume.sparse ? max(usual, 64) : usual)
        let name = request?.name ?? library.unusedName(installer.shortName)
        let made: UUID? = if let lock = request?.lock {
            await library.createEncrypted(name: name, system: installer.system, gigabytes: size, installer: file,
                                          password: lock.password, remember: lock.remember)
        } else {
            library.create(name: name, system: installer.system, gigabytes: size, installer: file)
        }
        guard let id = made, await library.diskMade(id),
            let machine = library.machines.first(where: { $0.id == id }) else { return }
        if let answers = request?.answers {
            do {
                try library.prepare(answers, for: machine, installing: file)
            } catch {
                // Not started: the installer would sit at its menu, and the person thinks it installs itself.
                library.problem = String(localized: "Could not prepare the automatic setup: \(error.localizedDescription)")
                return
            }
        }
        // Show the new machine, unless the user has since gone to look at something else.
        if library.page == .installers || library.page == .overview { library.page = .machine(id) }
        // The password was typed for this machine a moment ago: its first start does not ask for it again.
        library.passwordInHand[id] = request?.lock?.password
        let started = library.launch(library, machine)
        library.passwordInHand[id] = nil
        announce(ready: machine, started: started, in: library)
    }

    /// Say that a download became a machine, in the window and, to someone elsewhere, as a notification.
    private func announce(ready machine: Machine, started: Bool, in library: Library) {
        let words = started ? String(localized: "“\(machine.name)” is ready. Its installer is starting.")
            : String(localized: "“\(machine.name)” is ready.")
        notices.post(words, action: show(.machine(machine.id), in: library))
        library.announceDownload(
            title: machine.name,
            body: started ? String(localized: "It is ready. Its installer is starting.")
                : String(localized: "It is ready."),
            id: machine.id.uuidString + ".download")
    }

    private func announce(failed installer: Installer, why: String, in library: Library) {
        let words = String(localized: "Could not download \(installer.shortName)")
        notices.post(words, symbol: "exclamationmark.triangle", action: show(.installers, in: library))
        library.announceDownload(title: words, body: why, id: installer.id + ".download")
    }

    private func show(_ page: Page, in library: Library) -> Notice.Action {
        Notice.Action(title: String(localized: "Show")) { [weak library] in library?.page = page }
    }

    /// Try a download that failed once more. The same image that was said yes to is fetched at once; if the server now
    /// has another, or it no longer fits, it is offered again on Get an Installer for the person to look at.
    func retry(_ installer: Installer, into library: Library) {
        guard tasks[installer.id] == nil, !stillLife, let request = asked[installer.id] else { return }
        run(installer, .finding, in: library) { [self] in
            let found = try await offer(installer, with: library.macBinary, into: library.installers)
            try Task.checkCancellation()
            measure(library)
            guard found.file == request.file, shortfall(of: found, for: installer) == nil else {
                asked[installer.id] = nil
                states[installer.id] = .offered(found)
                library.page = .installers
                return
            }
            states[installer.id] = Self.first(of: found)
            try await bring(found, of: installer, into: library)
        }
    }

    /// `library` is given for a download, whose failure is told of; a look up only shows it where it was asked.
    private func run(
        _ installer: Installer, _ first: State, in library: Library? = nil,
        _ work: @escaping @MainActor () async throws -> Void
    ) {
        states[installer.id] = first
        let run = UUID()
        runs[installer.id] = run
        tasks[installer.id] = Task {
            defer { if runs[installer.id] == run { tasks[installer.id] = nil } }
            do {
                try await work()
            } catch {
                guard runs[installer.id] == run else { return }
                // Stopping the transfer surfaces as a URL error, not always as a cancellation.
                if error is CancellationError || (error as? URLError)?.code == .cancelled || Task.isCancelled {
                    asked[installer.id] = nil
                    states[installer.id] = nil
                } else {
                    let why = Self.words(of: error)
                    states[installer.id] = .failed(why)
                    if let library, asked[installer.id] != nil { announce(failed: installer, why: why, in: library) }
                }
            }
        }
    }

    /// What is said of a transfer that failed. A lost connection says what to do next, in place of the system's words.
    nonisolated static func words(of error: Error) -> String {
        if let error = error as? URLError {
            switch error.code {
            case .notConnectedToInternet, .networkConnectionLost, .dataNotAllowed, .internationalRoamingOff, .timedOut,
                 .cannotFindHost, .cannotConnectToHost, .dnsLookupFailed:
                return String(localized: "The Mac isn’t reaching the internet. Check the connection, then try again.")
            default: break
            }
        }
        return error.localizedDescription
    }

    /// Note how far a download has got, unless word of it arrives after the download is over.
    private func fetched(_ id: String, _ done: Int64, of total: Int64?) {
        guard tasks[id] != nil, states[id] != .checking else { return }
        let left = rates[id, default: TransferRate()].secondsLeft(done: done, total: total, at: .now)
        states[id] = .fetching(DownloadProgress(done: done, total: total, secondsLeft: left))
    }

    /// Where the file of a kept download is.
    nonisolated static func keptFile(_ offer: Offer, in folder: URL) -> URL {
        folder.appendingPathComponent(offer.file)
    }

    /// The room a kept download takes, if it is there.
    nonisolated static func keptBytes(_ offer: Offer, in folder: URL) -> Int64? {
        let values = try? keptFile(offer, in: folder).resourceValues(forKeys: [.totalFileAllocatedSizeKey, .fileSizeKey])
        return (values?.totalFileAllocatedSize ?? values?.fileSize).map(Int64.init)
    }

    /// Delete the file of a kept download, to give its room back. A machine made from it still points at the file as its
    /// installer, so it no longer finds it. Throws if it cannot be
    /// removed; a file that is already gone is not a problem.
    nonisolated static func removeKept(_ offer: Offer, in folder: URL) throws {
        let file = keptFile(offer, in: folder)
        guard FileManager.default.fileExists(atPath: file.path) else { return }
        try FileManager.default.removeItem(at: file)
    }

    /// Delete the kept file of `installer`, and offer it as one to be fetched again.
    func deleteKept(_ installer: Installer, into library: Library) {
        guard tasks[installer.id] == nil, case .offered(let offer) = states[installer.id], offer.kept else { return }
        do {
            try Self.removeKept(offer, in: library.installers)
            states[installer.id] = .offered(Offer(
                file: offer.file, url: offer.url, checksum: offer.checksum, bytes: offer.bytes, kept: false,
                seal: offer.seal))
        } catch {
            states[installer.id] = .failed(error.localizedDescription)
        }
    }

    /// Stop looking or fetching, or turn down what was offered.
    func cancel(_ installer: Installer) {
        if let task = tasks[installer.id] {
            task.cancel()
            // A look up or a check can go on for a while yet (macOS asks another program, and a large file takes long
            // to read), so it is let go of at once and the installer can be asked for again. A transfer ends by itself.
            switch states[installer.id] {
            case .finding, .checking: (runs[installer.id], tasks[installer.id]) = (nil, nil)
            default: return
            }
        }
        asked[installer.id] = nil
        states[installer.id] = nil
    }

    private func answer(_ request: URLRequest, sameHost: Bool = false) async throws -> (Data, URLResponse) {
        let host = request.url?.host() ?? "the server"
        guard let url = request.url, trusts(url) else { throw Failure.insecure(host) }
        // Not from the cache: Debian, Ubuntu and Archboot do not say how long a list may be kept, and a guess keeps an
        // old one for days, beside a new listing or a new signature.
        var fresh = request
        fresh.cachePolicy = .reloadIgnoringLocalCacheData
        let (data, response) = try await URLSession.shared.data(for: fresh)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw Failure.refused(host) }
        // Nor after being sent somewhere else.
        guard let end = response.url, trusts(end) else { throw Failure.insecure(host) }
        if sameHost, !Installer.answeredBy(url, end) { throw Failure.redirected(host) }
        return (data, response)
    }

    /// What is at `url`. The lists of checksums are only believed from the host they were asked of.
    private func text(_ url: URL) async throws -> String {
        String(decoding: try await data(url), as: UTF8.self)
    }

    private func data(_ url: URL) async throws -> Data {
        try await answer(URLRequest(url: url), sameHost: true).0
    }

    /// Whose signature a list of checksums has to carry; tests answer with keys of their own.
    @ObservationIgnored var signedBy: (Installer) -> Signatures.Rule? = Signatures.rule(for:)

    /// The list of checksums at `url`, and if `installer`'s distribution signs it, only as far as it is signed.
    private func list(_ url: URL, of installer: Installer) async throws -> String {
        let list: String?
        switch signedBy(installer) {
        // Signed over the image, which is checked when it is here.
        case nil, .image:
            list = try await text(url)
        case .detached(let suffix, let key):
            let signed = try await data(url)
            let signature = try await listSignature(URL(string: url.absoluteString + suffix)!, of: installer)
            list = Signatures.verifies(signed, signature: signature, key: key)
                ? String(decoding: signed, as: UTF8.self) : nil
        case .clearsigned(let key):
            list = Signatures.clearsigned(try await text(url), key: key)
        case .clearsignedAt(let signed, let key):
            let message = String(decoding: try await listSignature(signed, of: installer), as: UTF8.self)
            list = Signatures.clearsigned(message, key: key)
        case .signify(let file, let key, let holding):
            let folder = url.deletingLastPathComponent()
            let message = try await listSignature(folder.appendingPathComponent(file), of: installer)
            let signed = Signatures.signifyMessage(message, key: key)
            list = signed.flatMap { Installer.checksum(of: holding, in: $0) == nil ? nil : $0 }
        }
        guard let list else { throw Failure.unsigned(installer.shortName) }
        return list
    }

    /// The file at `url` that signs a list of checksums. A server that does not give it has answered, so what is said
    /// is that the signature is missing.
    private func listSignature(_ url: URL, of installer: Installer) async throws -> Data {
        do {
            return try await data(url)
        } catch Failure.refused {
            throw Failure.unsignedList(installer.shortName)
        }
    }

    /// The size of what is at `url`, without fetching it.
    private func length(of url: URL) async throws -> Int64? {
        var request = URLRequest(url: url)
        request.httpMethod = "HEAD"
        let length = try await answer(request).1.expectedContentLength
        return length > 0 ? length : nil
    }

    private func offer(_ installer: Installer, with macBinary: URL, into folder: URL) async throws -> Offer {
        if let lookUp { return try await lookUp(installer) }
        let url: URL
        var wanted: Installer.Checksum?
        if installer.system == .macos {
            url = try await restoreImage(with: macBinary)
        } else {
            let listing = try await text(installer.folder)
            let path = installer.folder.path(percentEncoded: true)
            let folderPath = path.hasSuffix("/") ? path : path + "/"
            guard let name = Installer.newest(in: listing, matching: installer.pattern, at: folderPath)
            else { throw Failure.notListed }
            // An installer that has checksums is not taken without one.
            switch installer.sums {
            case .sha256(let pattern):
                guard let sums = Installer.newest(in: listing, matching: pattern, at: folderPath),
                    let found = Installer.checksum(
                        of: name, in: try await list(installer.folder.appendingPathComponent(sums), of: installer))
                else { throw Failure.notListed }
                wanted = .sha256(found)
            case .blake2b(let sums):
                // The list is a folder above the images, and names them from there.
                let listed = "\(installer.folder.lastPathComponent)/\(name)"
                guard let found = Installer.checksum(
                    of: listed, in: try await list(sums, of: installer), tag: "BLAKE2b", digits: 128)
                else { throw Failure.notListed }
                wanted = .blake2b(found)
            case nil:
                break
            }
            url = installer.folder.appendingPathComponent(name)
            // A second list from another host has to say the same, and has to list the image.
            if let page = installer.confirmedBy, case .sha256(let first)? = wanted {
                guard Installer.checksum(of: name, in: try await text(page)) == first else { throw Failure.disagree(name) }
            }
        }
        let file = url.lastPathComponent
        var seal: Signatures.Seal?
        if case .image(let suffix, let key) = signedBy(installer) {
            // No signature, no download: fetched now, before anything large is.
            do {
                seal = Signatures.Seal(signature: try await data(URL(string: url.absoluteString + suffix)!), key: key)
            } catch Failure.refused {
                throw Failure.unsignedImage(installer.shortName)
            }
        }
        let bytes = try await length(of: url)
        let kept = Self.isKept(folder.appendingPathComponent(file), bytes: bytes, checksum: wanted)
        return Offer(file: file, url: url, checksum: wanted, bytes: bytes, kept: kept, seal: seal)
    }

    /// Whether `file` is an image fetched before. One with no checksum to hold it to has to be as large as the server
    /// says, if it does: a copy that was broken off would otherwise be taken for the whole for good.
    nonisolated static func isKept(_ file: URL, bytes: Int64?, checksum: Installer.Checksum?) -> Bool {
        FileManager.default.fileExists(atPath: file.path) && (checksum != nil || isWhole(file, bytes: bytes))
    }

    nonisolated private static func isWhole(_ file: URL, bytes: Int64?) -> Bool {
        guard let bytes else { return true }
        let size = try? FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber
        return size?.int64Value == bytes
    }

    private func fetch(_ offer: Offer, of installer: Installer, into folder: URL) async throws -> URL {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let destination = folder.appendingPathComponent(offer.file)
        if FileManager.default.fileExists(atPath: destination.path) {
            if let wanted = offer.checksum,
               try await Task.detached(operation: { try wanted.matches(destination) }).value == false {
                try Task.checkCancellation()
                try FileManager.default.removeItem(at: destination)
            } else if !Self.isKept(destination, bytes: offer.bytes, checksum: offer.checksum) {
                try FileManager.default.removeItem(at: destination)
            } else {
                // A kept image is held to the signature too: its checksum came from the same server it did.
                do {
                    try await Self.check(destination, against: offer.seal, of: installer)
                } catch let failure as Failure {
                    // Called off while it was being checked: the file stays, which a machine may be installing from.
                    try Task.checkCancellation()
                    try FileManager.default.removeItem(at: destination)
                    throw failure
                }
                return destination
            }
        }
        // Called off while a damaged copy was being read: nothing is fetched for it.
        try Task.checkCancellation()
        let id = installer.id
        states[id] = .fetching(DownloadProgress(total: offer.bytes))
        rates[id] = nil
        let expected = offer.bytes
        let temporary = try await Self.download(offer.url) { [weak self] done, total in
            Task { @MainActor in self?.fetched(id, done, of: total ?? expected) }
        }
        defer { try? FileManager.default.removeItem(at: temporary) }
        states[id] = .checking
        if let wanted = offer.checksum {
            let matches = try await Task.detached { try wanted.matches(temporary) }.value
            guard matches else { throw Failure.corrupt }
        } else if !Self.isWhole(temporary, bytes: offer.bytes) {
            throw Failure.corrupt
        }
        try await Self.check(temporary, against: offer.seal, of: installer)
        try Task.checkCancellation()
        try FileManager.default.moveItem(at: temporary, to: destination)
        return destination
    }

    /// Throws unless `file` carries the signature of `seal`, if there is one to carry.
    nonisolated private static func check(
        _ file: URL, against seal: Signatures.Seal?, of installer: Installer
    ) async throws {
        guard let seal else { return }
        let good = try await Task.detached {
            try Signatures.verifies(file: file, signature: seal.signature, key: seal.key)
        }.value
        guard good else { throw Failure.badImage(installer.shortName) }
    }

    /// Ask `notvm-mac` where the newest macOS for this Mac is.
    private func restoreImage(with program: URL) async throws -> URL {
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
        return url
    }

    enum Failure: LocalizedError {
        case refused(String), insecure(String), redirected(String), disagree(String), unsigned(String),
            unsignedList(String), unsignedImage(String), badImage(String), notListed, corrupt, noMac(String)
        var errorDescription: String? {
            switch self {
            case .noMac(let why): why.isEmpty
                ? String(localized: "Could not get macOS from Apple. Check your internet connection and try again.")
                : String(localized: "Could not get macOS from Apple. \(why)")
            case .refused(let host): String(localized: "\(host) did not answer.")
            case .insecure(let host): String(localized: "\(host) did not answer over a secure connection.")
            case .redirected(let host): String(localized: "\(host) sent the list of checksums to another server, so it was not used.")
            case .disagree(let file): String(localized: """
                The distributor’s two lists of checksums do not agree about \(file), so it was not downloaded.
                """)
            case .unsigned(let name): String(localized: """
                The signature on \(name)’s list of checksums is not right, so nothing was downloaded. Try again later.
                """)
            case .unsignedList(let name): String(localized: """
                The signature of \(name)’s list of checksums could not be fetched, so nothing was downloaded. Try again later.
                """)
            case .unsignedImage(let name): String(localized: """
                The signature of the \(name) image could not be fetched, so nothing was downloaded. Try again later.
                """)
            case .badImage(let name): String(localized: """
                The signature on the \(name) image is not right, so it was deleted. Try again later.
                """)
            case .notListed: String(localized: """
                The image is no longer where it was. Try the distribution’s own page.
                """)
            case .corrupt: String(localized: "The download was damaged, so it was deleted. Try again.")
            }
        }
    }

    /// Fetch `url` to a temporary file, telling `progress` how much of it has come, and of how much if the server says.
    nonisolated static func download(
        _ url: URL, progress: @escaping @Sendable (_ done: Int64, _ total: Int64?) -> Void
    ) async throws -> URL {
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
        /// By a clock that is never set back.
        private var told: ContinuousClock.Instant?
        private let report: @Sendable (Int64, Int64?) -> Void

        init(_ report: @escaping @Sendable (Int64, Int64?) -> Void) { self.report = report }

        func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData _: Int64,
                        totalBytesWritten written: Int64, totalBytesExpectedToWrite total: Int64) {
            // Often enough to watch, and no more.
            let now = ContinuousClock.now
            if let told, now - told < .milliseconds(250), written != total { return }
            told = now
            report(written, total > 0 ? total : nil)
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
