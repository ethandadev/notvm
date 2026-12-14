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

    /// Plays `url` from its beginning, with its sound.
    func start(_ url: URL) {
        stop()
        let player = AVPlayer(url: url)
        self.player = player
        player.play()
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
        .accessibilityAddTraits(.isModal)
    }
}

/// AVKit's own player and controls.
private struct FilmPlayerView: NSViewRepresentable {
    let player: AVPlayer?

    func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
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
