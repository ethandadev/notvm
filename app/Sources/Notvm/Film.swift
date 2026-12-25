import AVKit
import SwiftUI

// The film the welcome's first step offers: the button that asks for it, and the screen it plays on, over the welcome.

/// Whether the film is showing, and its player, which exists only while it is: nothing is loaded, and nothing makes a
/// sound, until the film is asked for.
@MainActor
@Observable
final class FilmScreening {
    /// The film the app carries, which `scripts/build-app.sh` puts there. A copy run from the checkout, as by
    /// `swift run`, has none, and offers none.
    nonisolated static var bundled: URL? { Bundle.main.url(forResource: "Film", withExtension: "mp4") }

    private(set) var player: AVPlayer?

    /// Whether the welcome starts the film by itself: it does, with its sound, unless Reduce Motion is on, or
    /// VoiceOver, which the sound would talk over. Then it waits on its first frame for a press of Play.
    nonisolated static func playsByItself(reduceMotion: Bool, voiceOver: Bool) -> Bool { !reduceMotion && !voiceOver }

    /// Plays `url` from its beginning, with its sound; or, with `playing` false, holds it on its first frame, for the
    /// player's own Play button to start.
    func start(_ url: URL, playing: Bool = true) {
        stop()
        let player = AVPlayer(url: url)
        self.player = player
        if playing { player.play() }
    }

    /// Silences the film at once and lets its player go.
    func stop() {
        player?.pause()
        player?.replaceCurrentItem(with: nil)
        player = nil
    }
}

/// Asks for the film. A secondary button, as Back is, so that the way on stays the one that stands out.
struct FilmButton: View {
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Label("Watch the Film", systemImage: "play.fill")
        }
        .welcomeButton(.glass)
        .controlSize(.large)
        .accessibilityHint("Plays a short film about notvm, with sound")
    }
}

/// The film, in the welcome's place until Done or Escape: the welcome is wider than it is high by less than the film
/// is, so Done has a strip above the picture and the player's controls have the room below it.
struct FilmScreen: View {
    /// Nil only in a picture of the welcome.
    let player: AVPlayer?
    let done: () -> Void
    @Environment(\.stillFrame) private var stillFrame

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Spacer()
                Button("Done", action: done)
                    .welcomeButton(.glass)
                    .controlSize(.large)
                    .keyboardShortcut(.cancelAction)
                    .accessibilityHint("Closes the film")
            }
            .padding(.horizontal, 12)
            .frame(height: 52)
            if stillFrame {
                // The image renderer cannot draw a player, so its picture's place is marked instead.
                Rectangle()
                    .fill(Color(white: 0.12))
                    .aspectRatio(16 / 9, contentMode: .fit)
                    .overlay { Image(systemName: "play.fill").font(.system(size: 40)).foregroundStyle(.white.opacity(0.6)) }
                    .frame(maxHeight: .infinity)
            } else {
                FilmPlayerView(player: player)
            }
        }
        .frame(width: 720, height: 540)
        .background(.black)
        .environment(\.colorScheme, .dark)
        .onExitCommand(perform: done)
        // So that VoiceOver looks again, at the film and then at the welcome.
        .onAppear { AccessibilityNotification.ScreenChanged().post() }
        .onDisappear { AccessibilityNotification.ScreenChanged().post() }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("The notvm film")
        .accessibilityValue("""
            It shows Linux and Windows 11 machines that take themselves for laptops, with snapshots, suspending, \
            immersive mode and the command palette. It says that notvm is slower than Apple’s framework on purpose, \
            is written in Rust, is free and open source, and ends with how to install it.
            """)
        .accessibilityAddTraits(.isModal)
    }
}

/// Pauses when its window closes, or the window its sheet hangs from. A window that closes does not take the views in
/// it away, so nothing else would stop the film, which would be heard with nowhere to be seen.
private final class FilmView: AVPlayerView {
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        let center = NotificationCenter.default
        center.removeObserver(self, name: NSWindow.willCloseNotification, object: nil)
        if window != nil {
            center.addObserver(self, selector: #selector(windowWillClose), name: NSWindow.willCloseNotification,
                               object: nil)
        }
    }

    @objc private func windowWillClose(_ notification: Notification) {
        guard let closing = notification.object as? NSWindow,
              closing === window || closing === window?.sheetParent else { return }
        player?.pause()
    }
}

/// AVKit's own player and controls.
private struct FilmPlayerView: NSViewRepresentable {
    let player: AVPlayer?

    func makeNSView(context: Context) -> AVPlayerView {
        let view = FilmView()
        view.controlsStyle = .inline
        view.allowsPictureInPicturePlayback = false
        view.appearance = NSAppearance(named: .darkAqua)
        view.player = player
        // So that Space plays and pauses at once.
        DispatchQueue.main.async { [weak view] in view?.window?.makeFirstResponder(view) }
        return view
    }

    func updateNSView(_ view: AVPlayerView, context: Context) {
        if view.player !== player { view.player = player }
    }

    static func dismantleNSView(_ view: AVPlayerView, coordinator: ()) {
        view.player = nil
    }
}
