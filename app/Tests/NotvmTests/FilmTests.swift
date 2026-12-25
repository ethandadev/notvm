import AVKit
import SwiftUI
import Testing

@testable import Notvm

@Test func theAppsFilmIsSmallAndPlaysOnAMac() async throws {
    let film = OnboardingSnapshots.film
    let bytes = try #require(try film.resourceValues(forKeys: [.fileSizeKey]).fileSize)
    #expect(bytes < 9_000_000)
    let asset = AVURLAsset(url: film)
    let picture = try #require(try await asset.loadTracks(withMediaType: .video).first)
    let format = try #require(try await picture.load(.formatDescriptions).first)
    #expect(CMFormatDescriptionGetMediaSubType(format) == kCMVideoCodecType_HEVC, "HEVC, tagged hvc1")
    #expect(try await picture.load(.naturalSize) == CGSize(width: 1920, height: 1080))
    #expect(try await asset.loadTracks(withMediaType: .audio).count == 1)
    #expect(abs(try await asset.load(.duration).seconds - 52.5) < 0.1)
    #expect(try await asset.load(.isPlayable))
}

/// A film that is not there, so that a test which plays it is not heard.
private let silent = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("no-film-\(UUID().uuidString).mp4")

/// Half a minute of silence, for a test that needs the film truly playing.
private func silence(seconds: Int = 30) throws -> URL {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("silence-\(UUID().uuidString).wav")
    let format = try #require(AVAudioFormat(standardFormatWithSampleRate: 8000, channels: 1))
    let buffer = try #require(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(8000 * seconds)))
    buffer.frameLength = buffer.frameCapacity
    try AVAudioFile(forWriting: url, settings: format.settings).write(from: buffer)
    return url
}

@Test @MainActor func theFilmHasAPlayerOnlyWhileItShows() throws {
    let screening = FilmScreening()
    #expect(screening.player == nil)
    screening.start(silent)
    let player = try #require(screening.player)
    #expect(!player.isMuted && player.volume == 1)
    #expect(player.currentItem != nil)
    screening.stop()
    #expect(screening.player == nil)
    #expect(player.currentItem == nil && player.rate == 0)
}

/// Run from the checkout, or by a test, there is no film in the bundle and so no button.
@Test func onlyTheAppCarriesTheFilm() {
    #expect(FilmScreening.bundled == nil)
}

/// The welcome in a window that is never ordered in, driven as VoiceOver and the keyboard drive it.
@MainActor
@Suite struct FilmInTheWelcome {
    /// Presses the button VoiceOver would find by `label`, if there is one. SwiftUI's own elements declare no
    /// protocol, and so are asked by name.
    private func press(_ label: String, in element: Any) -> Bool {
        guard let element = element as? NSObject else { return false }
        func value(_ key: String) -> Any? {
            element.responds(to: NSSelectorFromString(key)) ? element.value(forKey: key) : nil
        }
        if value("accessibilityRole") as? String == NSAccessibility.Role.button.rawValue,
           value("accessibilityLabel") as? String == label {
            element.perform(NSSelectorFromString("accessibilityPerformPress"))
            return true
        }
        return (value("accessibilityChildren") as? [Any] ?? []).contains { press(label, in: $0) }
    }

    /// Presses `label` as soon as there is a button for it.
    private func pressWhenThere(_ label: String, in element: Any) async throws -> Bool {
        var pressed = false
        try await eventually { pressed = press(label, in: element); return pressed }
        return pressed
    }

    private func players(in view: NSView) -> [AVPlayerView] {
        (view as? AVPlayerView).map { [$0] } ?? view.subviews.flatMap { players(in: $0) }
    }

    private func type(_ characters: String, code: UInt16, in window: NSWindow) throws {
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
            context: nil, characters: characters, charactersIgnoringModifiers: characters, isARepeat: false,
            keyCode: code))
        _ = window.performKeyEquivalent(with: event)
    }

    private func settle() async throws { try await Task.sleep(for: .milliseconds(1200)) }

    /// Waits for `condition` to hold, and returns as soon as it does. SwiftUI and AVFoundation act on later turns of
    /// the main run loop, which the other tests share and may keep busy for seconds, so a fixed wait can end before
    /// they have had one; only a bound that a failure, and not a busy machine, reaches is a fair one.
    private func eventually(_ condition: () -> Bool) async throws {
        let start = ContinuousClock.now
        while !condition(), ContinuousClock.now - start < .seconds(30) { try await Task.sleep(for: .milliseconds(20)) }
    }

    @Test func theFilmStopsWhenItsWindowCloses() async throws {
        let film = try silence()
        defer { try? FileManager.default.removeItem(at: film) }
        let suite = "notvm-film-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
        NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                                     with: NSNumber(value: true), with: "AXEnhancedUserInterface")
        let hosting = NSHostingView(rootView: OnboardingView(film: film, opensFilm: false)
            .environment(Library())
            .defaultAppStorage(store))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 720, height: 540), styleMask: [.titled, .closable],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        defer { window.contentView = NSView() }
        hosting.layoutSubtreeIfNeeded()

        #expect(try await pressWhenThere("Watch the Film", in: hosting))
        try await eventually { players(in: hosting).first?.player?.rate == 1 }
        let player = try #require(players(in: hosting).first?.player)
        #expect(player.rate == 1)
        // Another window closing is nothing to the film.
        let other = NSWindow(contentRect: .zero, styleMask: [.titled, .closable], backing: .buffered, defer: false)
        other.isReleasedWhenClosed = false
        other.close()
        #expect(player.rate == 1)
        window.close()
        #expect(player.rate == 0, "the film played on after its window closed")
    }

    @Test func theFilmStartsWhenTheWelcomeAppearsAndEscapeClosesIt() async throws {
        let film = try silence()
        defer { try? FileManager.default.removeItem(at: film) }
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("film-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let suite = "notvm-film-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
        NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                                     with: NSNumber(value: true), with: "AXEnhancedUserInterface")
        let hosting = NSHostingView(rootView: OnboardingView(film: film)
            .environment(Library())
            .defaultAppStorage(store))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 720, height: 540), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        defer { window.contentView = NSView() }
        hosting.layoutSubtreeIfNeeded()

        try await eventually { !players(in: hosting).isEmpty }
        let shown = try #require(players(in: hosting).first, "the film did not start by itself")
        let player = try #require(shown.player)
        // Under Reduce Motion, or with VoiceOver on, it waits on its first frame instead.
        let playing = FilmScreening.playsByItself(reduceMotion: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion,
                                                  voiceOver: NSWorkspace.shared.isVoiceOverEnabled)
        try await eventually { (player.rate == 1) == playing }
        #expect((player.rate == 1) == playing)

        try type("\u{1b}", code: 53, in: window)
        try await eventually { players(in: hosting).isEmpty }
        #expect(players(in: hosting).isEmpty, "Escape did not close the film")
        #expect(player.currentItem == nil)
        #expect(!store.bool(forKey: Settings.onboarded), "Escape closed the welcome too")
        #expect(try await pressWhenThere("Watch the Film", in: hosting), "the welcome is not under the film")
    }

    @Test func theFilmClosesByItselfAtItsEndAndDoesNotStartTheNextTime() async throws {
        let film = try silence(seconds: 1)
        defer { try? FileManager.default.removeItem(at: film) }
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("film-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let suite = "notvm-film-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
        NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                                     with: NSNumber(value: true), with: "AXEnhancedUserInterface")
        // The welcome has been through once, so the film waits to be asked for.
        store.set(true, forKey: Settings.onboarded)
        let hosting = NSHostingView(rootView: OnboardingView(film: film)
            .environment(Library())
            .defaultAppStorage(store))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 720, height: 540), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        defer { window.contentView = NSView() }
        hosting.layoutSubtreeIfNeeded()
        try await settle()
        #expect(players(in: hosting).isEmpty, "the film started by itself a second time")

        #expect(try await pressWhenThere("Watch the Film", in: hosting))
        try await eventually { !players(in: hosting).isEmpty }
        #expect(!players(in: hosting).isEmpty)
        try await eventually { players(in: hosting).isEmpty }
        #expect(players(in: hosting).isEmpty, "the film stayed on its last frame")
    }

    @Test func escapeClosesTheFilmAndNotTheWelcome() async throws {
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("film-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let suite = "notvm-film-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
        // SwiftUI describes its controls only once an assistive app asks; this asks as one would.
        NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                                     with: NSNumber(value: true), with: "AXEnhancedUserInterface")
        let hosting = NSHostingView(rootView: OnboardingView(film: silent, opensFilm: false)
            .environment(Library())
            .defaultAppStorage(store))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 720, height: 540), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        hosting.layoutSubtreeIfNeeded()
        try await settle()
        #expect(players(in: hosting).isEmpty)

        #expect(try await pressWhenThere("Watch the Film", in: hosting), "no button for the film")
        try await eventually { !players(in: hosting).isEmpty }
        let shown = try #require(players(in: hosting).first, "the film did not open")
        let player = try #require(shown.player)
        // VoiceOver is kept to the film: nothing under it is there to be found.
        #expect(!press("Skip", in: hosting) && !press("Show Me", in: hosting))

        // Return is Show Me's, which must not be pressed from under the film.
        try type("\r", code: 36, in: window)
        try await settle()
        #expect(players(in: hosting).count == 1)

        // Escape is Skip's too, on this step.
        try type("\u{1b}", code: 53, in: window)
        try await eventually { players(in: hosting).isEmpty }
        #expect(players(in: hosting).isEmpty, "Escape did not close the film")
        #expect(player.currentItem == nil && shown.player == nil, "the player was kept")
        #expect(!store.bool(forKey: Settings.onboarded), "Escape skipped the welcome too")
        // Still on the first step, where the button is: the film opens again from it.
        #expect(try await pressWhenThere("Watch the Film", in: hosting), "Return moved on from the first step")
        try await eventually { players(in: hosting).count == 1 }
        #expect(players(in: hosting).count == 1)

        // Done does what Escape does.
        #expect(try await pressWhenThere("Done", in: hosting))
        try await eventually { players(in: hosting).isEmpty }
        #expect(players(in: hosting).isEmpty)
        #expect(!window.isVisible)

        // The welcome closing with the film still showing stops it too.
        #expect(try await pressWhenThere("Watch the Film", in: hosting))
        try await eventually { !players(in: hosting).isEmpty }
        let left = try #require(players(in: hosting).first?.player)
        window.contentView = NSView()
        try await settle()
        #expect(left.currentItem == nil && left.rate == 0, "the film played on after the welcome closed")
    }
}

@Test @MainActor func theFilmCanWaitOnItsFirstFrame() throws {
    let screening = FilmScreening()
    screening.start(silent, playing: false)
    let player = try #require(screening.player)
    #expect(player.rate == 0 && player.currentItem != nil)
    screening.stop()
}

@Test func reduceMotionAndVoiceOverKeepTheFilmFromStartingByItself() {
    #expect(FilmScreening.playsByItself(reduceMotion: false, voiceOver: false))
    #expect(!FilmScreening.playsByItself(reduceMotion: true, voiceOver: false))
    #expect(!FilmScreening.playsByItself(reduceMotion: false, voiceOver: true))
    #expect(!FilmScreening.playsByItself(reduceMotion: true, voiceOver: true))
}
