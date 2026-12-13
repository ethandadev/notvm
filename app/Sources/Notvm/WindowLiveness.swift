import AppKit
import SwiftUI

extension EnvironmentValues {
    /// Whether the welcome's window is in front and can be seen. What moves on its own moves only while it is.
    @Entry var welcomeLive = true
}

extension View {
    /// Sets `welcomeLive` for everything inside, from the window this view ends up in.
    func tracksWindowLiveness() -> some View { modifier(Liveness()) }
}

private struct Liveness: ViewModifier {
    @State private var live = true
    @Environment(\.stillFrame) private var stillFrame

    func body(content: Content) -> some View {
        content
            .environment(\.welcomeLive, live)
            .background {
                // A picture of the welcome has no window to watch.
                if !stillFrame { WindowProbe(live: $live).frame(width: 0, height: 0).accessibilityHidden(true) }
            }
    }
}

/// An empty AppKit view whose only job is to find its window and say when it stops being key or visible.
private struct WindowProbe: NSViewRepresentable {
    @Binding var live: Bool

    func makeNSView(context: Context) -> ProbeView {
        let view = ProbeView()
        view.changed = { live in if self.live != live { self.live = live } }
        return view
    }

    func updateNSView(_ view: ProbeView, context: Context) {
        view.changed = { live in if self.live != live { self.live = live } }
    }
}

private final class ProbeView: NSView {
    var changed: ((Bool) -> Void)?
    private var observers: [NSObjectProtocol] = []

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        observers.forEach { NotificationCenter.default.removeObserver($0) }
        observers = []
        guard let window else { return }
        let names: [Notification.Name] = [
            NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification,
            NSWindow.didChangeOcclusionStateNotification,
        ]
        for name in names {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) {
                [weak self] _ in MainActor.assumeIsolated { self?.report() }
            })
        }
        report()
    }

    private func report() {
        guard let window else { return }
        changed?(window.isKeyWindow && window.occlusionState.contains(.visible))
    }
}
