import AppKit
import Observation
import os

extension Settings {
    /// Whether the app checks for updates by itself. Not set until the user has been asked, or has chosen in Settings.
    static let checkForUpdates = "checkForUpdates"
    static let lastUpdateCheck = "lastUpdateCheck"
    /// The version the user said to skip, which the app no longer brings up by itself.
    static let skippedUpdate = "skippedUpdate"
}

/// Checks for a newer notvm, when asked and, once the user has said so, at most once a day; and installs it when told.
@MainActor @Observable
final class Updater {
    static let shared = Updater()
    /// The update window's.
    static let windowID = "updates"
    /// The most often it checks by itself.
    static let day: TimeInterval = 86_400

    /// A newer release, and why this copy cannot be replaced with it, if it cannot.
    struct Offer: Equatable {
        let release: Release
        let refusal: Refusal?
    }

    enum Phase: Equatable {
        case idle, checking
        case upToDate(AppVersion)
        case offered(Offer)
        case downloading(Offer, Double)
        case verifying(Offer)
        case installing(Offer)
        /// In place: only opening it is left.
        case installed(Release)
        case failed(String, Offer?)
    }

    /// What the updater does to the Mac and asks of the network, which tests stand in for.
    struct Services {
        var latest: @Sendable () async throws -> Release?
        var refusal: @Sendable () -> Refusal?
        var download: @Sendable (Release, URL, @escaping @Sendable (Double) -> Void) async throws -> URL
        var stage: @Sendable (Release, URL, _ workspace: URL) throws -> UpdateInstallation.Staged
        var install: @Sendable (UpdateInstallation.Staged) throws -> Void
        /// How many notvm processes besides this one run from this copy.
        var processes: @MainActor () -> Int
        /// Quit, to open again as the new copy.
        var relaunch: @MainActor () throws -> Void
        var now: @MainActor () -> Date = { .now }
    }

    private(set) var phase = Phase.idle
    /// What stood in the way of the last install that did not go ahead.
    private(set) var held: [Blocker] = []
    /// Whether it checks by itself; nil until the user has said.
    private(set) var automatic: Bool?
    private(set) var lastChecked: Date?

    /// This copy's version; nil when it does not say, as a build run from the checkout does not.
    let current: AppVersion?
    /// Whether the welcome had been seen before this launch: only then is the question about checking asked.
    let welcomed: Bool
    @ObservationIgnored private let store: UserDefaults
    @ObservationIgnored private let services: Services
    @ObservationIgnored private var task: Task<Void, Never>?
    /// Raised with each check or install, so that one that has been replaced or cancelled says nothing more.
    @ObservationIgnored private var run = 0
    @ObservationIgnored private var schedule: Task<Void, Never>?
    @ObservationIgnored private weak var library: Library?
    @ObservationIgnored private var openWindow: (@MainActor () -> Void)?
    @ObservationIgnored private static let log = Logger(subsystem: "dev.ethanda.notvm", category: "updates")

    init(services: Services = .live, store: UserDefaults = .standard, current: AppVersion? = Updater.bundleVersion) {
        (self.services, self.store, self.current) = (services, store, current)
        automatic = store.object(forKey: Settings.checkForUpdates) as? Bool
        lastChecked = (store.object(forKey: Settings.lastUpdateCheck) as? Double).map(Date.init(timeIntervalSince1970:))
        welcomed = store.bool(forKey: Settings.onboarded)
    }

    nonisolated static var bundleVersion: AppVersion? {
        (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String).flatMap(AppVersion.init)
    }

    private var skipped: AppVersion? { store.string(forKey: Settings.skippedUpdate).flatMap(AppVersion.init) }

    // MARK: Checking

    /// Turn checking by itself on or off, from the question or from Settings.
    func setAutomatic(_ on: Bool) {
        automatic = on
        store.set(on, forKey: Settings.checkForUpdates)
        if on { checkIfDue() }
    }

    /// Whether the question about checking by itself is put now: once, on a launch after the one the welcome was seen
    /// in, and never on top of anything else.
    func mayAsk(_ library: Library, sheetOpen: Bool) -> Bool {
        automatic == nil && welcomed && !sheetOpen && !library.welcoming && !library.creating && !library.adding
            && !library.showingPalette && library.problem == nil && library.removing == nil && library.stopping == nil
            && library.trying == nil
    }

    /// Once the main window is up: from now on, check daily if asked to. `open` shows the update window.
    func start(library: Library, open: @escaping @MainActor () -> Void) {
        (self.library, openWindow) = (library, open)
        guard schedule == nil else { return }
        schedule = Task {
            // After the window has settled, and then often enough that a day is not much overshot.
            try? await Task.sleep(for: .seconds(5))
            while !Task.isCancelled {
                checkIfDue()
                try? await Task.sleep(for: .seconds(3_600))
            }
        }
    }

    /// Whether a day has passed since the last check, and checking by itself is on.
    var isDue: Bool {
        guard automatic == true else { return false }
        guard let lastChecked else { return true }
        let since = services.now().timeIntervalSince(lastChecked)
        // A clock set back since does not stop the checks for good.
        return since >= Self.day || since < 0
    }

    func checkIfDue() {
        guard isDue, phase == .idle, library?.welcoming != true else { return }
        check(userInitiated: false)
    }

    /// Ask GitHub for the newest release. Asked for by the user, it says what it found, even when that is nothing new or
    /// a failure; by itself, it says nothing unless there is a newer release that has not been skipped.
    func check(userInitiated: Bool) {
        switch phase {
        // What is going on is shown already.
        case .downloading, .verifying, .installing, .installed: return
        case .checking where userInitiated: return
        default: break
        }
        task?.cancel()
        run += 1
        if userInitiated { (phase, held) = (.checking, []) }
        let before = lastChecked
        noteChecked(services.now())
        let this = run
        task = Task { await look(userInitiated: userInitiated, run: this, before: before) }
    }

    private func noteChecked(_ date: Date?) {
        lastChecked = date
        store.set(date?.timeIntervalSince1970, forKey: Settings.lastUpdateCheck)
    }

    private func look(userInitiated: Bool, run this: Int, before: Date?) async {
        do {
            let release = try await services.latest()
            guard this == run else { return }
            guard let current else {
                if userInitiated {
                    phase = .failed(String(localized: "This copy of notvm does not say which version it is."), nil)
                }
                return
            }
            // Never one that is not newer.
            guard let release, release.version > current else {
                if userInitiated { phase = .upToDate(current) }
                return
            }
            guard userInitiated || release.version != skipped else { return }
            let refusal = services.refusal
            let offer = Offer(release: release, refusal: await Task.detached { refusal() }.value)
            guard this == run, userInitiated || phase == .idle else { return }
            phase = .offered(offer)
            if !userInitiated { openWindow?() }
        } catch is CancellationError {
        } catch {
            guard this == run else { return }
            // A check that never got to GitHub does not use up the day's.
            if case UpdateError.offline = error { noteChecked(before) }
            Self.log.error("checking for updates failed: \(error.localizedDescription, privacy: .private)")
            if userInitiated { phase = .failed(error.localizedDescription, nil) }
        }
    }

    /// Do not bring this version up again by itself.
    func skip() {
        guard case .offered(let offer) = phase else { return }
        store.set(offer.release.version.description, forKey: Settings.skippedUpdate)
        (phase, held) = (.idle, [])
    }

    // MARK: Installing

    private func blockers(_ library: Library) -> [Blocker] {
        Blocker.found(running: library.running.count, busy: library.busy.count, working: library.working.count,
                      downloading: library.downloads.active.count, processes: services.processes())
    }

    /// Download the release on offer, check it, put it where this copy is, and open it.
    func install(library: Library) {
        let offer: Offer
        switch phase {
        case .offered(let found): offer = found
        case .failed(_, let found?): offer = found
        default: return
        }
        guard offer.refusal == nil else { return }
        held = blockers(library)
        guard held.isEmpty else {
            phase = .offered(offer)
            return
        }
        run += 1
        phase = .downloading(offer, 0)
        let this = run
        task = Task { await replace(offer, library: library, run: this) }
    }

    private func replace(_ offer: Offer, library: Library, run this: Int) async {
        let workspace = FileManager.default.temporaryDirectory
            .appendingPathComponent("notvm-update-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: workspace) }
        do {
            // Private: nothing else running as another user can change what is checked before it is used.
            try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: false,
                                                    attributes: [.posixPermissions: 0o700])
            let image = try await services.download(offer.release, workspace) { [weak self] done in
                Task { @MainActor in self?.downloaded(done, run: this) }
            }
            guard this == run else { return }
            phase = .verifying(offer)
            let stage = services.stage
            let copy = try await Task.detached { try stage(offer.release, image, workspace) }.value
            guard this == run else { return copy.discard() }
            // Something may have started since the install was asked for.
            held = blockers(library)
            guard held.isEmpty else {
                phase = .offered(offer)
                return copy.discard()
            }
            phase = .installing(offer)
            let install = services.install
            try await Task.detached { try install(copy) }.value
            phase = .installed(offer.release)
            // Something started in the last moment keeps this copy open; the new one then starts next time.
            if blockers(library).isEmpty { relaunch() } else { openWindow?() }
        } catch UpdateError.needsNewerMacOS(_, let needed, let have) where this == run {
            // Trying again would end the same way.
            phase = .offered(Offer(release: offer.release, refusal: .needsNewerMacOS(needed: needed, have: have)))
        } catch {
            guard this == run, !(error is CancellationError) else { return }
            Self.log.error("the update failed: \(error.localizedDescription, privacy: .private)")
            phase = .failed(error.localizedDescription, offer)
            // It may have been closed while the new copy was going in.
            openWindow?()
        }
    }

    private func downloaded(_ done: Double, run this: Int) {
        guard this == run, case .downloading(let offer, let before) = phase, done > before else { return }
        phase = .downloading(offer, done)
    }

    /// Quit, to open again as the new copy.
    func relaunch() {
        do {
            try services.relaunch()
        } catch {
            Self.log.error("could not reopen: \(error.localizedDescription, privacy: .private)")
        }
    }

    /// Stop checking or downloading. Once the new copy is going in, it goes in.
    func cancel() {
        switch phase {
        case .checking: phase = .idle
        case .downloading(let offer, _), .verifying(let offer): phase = .offered(offer)
        default: return
        }
        run += 1
        task?.cancel()
    }

    /// The update window has been closed: whatever it was waiting for is over.
    func windowClosed() {
        cancel()
        switch phase {
        case .offered, .upToDate, .failed: (phase, held) = (.idle, [])
        default: break
        }
    }

    /// Until what is being done is done, for tests.
    func settle() async {
        await task?.value
    }

    /// Show the window in `phase`, for a picture of it.
    func pose(_ phase: Phase, held: [Blocker] = []) {
        (self.phase, self.held) = (phase, held)
    }
}

extension Updater.Services {
    static var live: Updater.Services {
        Updater.Services(
            latest: { try await ReleaseFeed().latest() },
            refusal: { Refusal.check(Bundle.main.bundleURL, identity: CodeSignature.runningApp()) },
            download: { try await ImageDownload().fetch($0, into: $1, progress: $2) },
            stage: { release, image, workspace in
                // What the new copy has to be comes from this one's own signature, never from the release.
                guard let me = CodeSignature.runningApp(), let identifier = me.identifier, let team = me.team,
                      let current = Updater.bundleVersion else { throw UpdateError.notDeveloperID }
                let expected = AppExpectation(
                    identifier: identifier, team: team, version: release.version, newerThan: current,
                    system: AppVersion(ProcessInfo.processInfo.operatingSystemVersion))
                return try UpdateInstallation(app: Bundle.main.bundleURL, expected: expected, workspace: workspace)
                    .stage(image)
            },
            install: { try $0.install() },
            processes: { AppProcesses.inside(Bundle.main.bundleURL).count },
            relaunch: {
                let shell = try Relaunch.after(getpid(), run: Relaunch.open(Bundle.main.bundleURL))
                // Returns only if quitting was refused, and then the shell must not open a second copy later.
                NSApp.terminate(nil)
                shell.terminate()
            })
    }
}
