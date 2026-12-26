import AppKit
import SwiftUI

/// The update window: what a check found, and the install as it goes.
struct UpdateScene: Scene {
    let library: Library

    var body: some Scene {
        Window("Software Update", id: Updater.windowID) {
            UpdateWindow().environment(library)
        }
        .windowResizability(.contentSize)
        // It is not opened with the app, and not brought back with it.
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()
    }
}

/// Check for Updates…, in the app's own menu.
struct UpdateCommands: Commands {
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(after: .appInfo) {
            Button("Check for Updates…") {
                openWindow(id: Updater.windowID)
                Updater.shared.check(userInitiated: true)
            }
        }
    }
}

struct UpdateWindow: View {
    var updater = Updater.shared
    /// The app's icon, which a picture of the window has no app to ask for.
    var icon: NSImage? = NSApp?.applicationIconImage
    @Environment(Library.self) private var library
    @Environment(\.dismissWindow) private var dismissWindow
    @Environment(\.openURL) private var openURL
    @Environment(\.stillFrame) private var stillFrame

    var body: some View {
        VStack(alignment: .leading, spacing: 16) { content }
            .padding(20)
            .frame(width: 520, alignment: .leading)
            // A picture has no window to watch.
            .background { if !stillFrame { CloseProbe { updater.windowClosed() }.accessibilityHidden(true) } }
            .roundControls()
    }

    private func close() {
        updater.windowClosed()
        dismissWindow(id: Updater.windowID)
    }

    private var have: String {
        updater.current.map { String(localized: "You have notvm \($0.description).") } ?? ""
    }

    @ViewBuilder private var content: some View {
        switch updater.phase {
        case .idle:
            header(String(localized: "Software Update"), have)
            buttons {
                Spacer()
                Button("Check for Updates") { updater.check(userInitiated: true) }.prominent()
            }
        case .checking:
            header(String(localized: "Checking for updates…"),
                   String(localized: "Asking GitHub for the newest release. Nothing else is sent."))
            bar(nil)
            buttons {
                Spacer()
                Button("Cancel") { close() }.actionButton(.glass).keyboardShortcut(.cancelAction)
            }
        case .upToDate(let version):
            header(String(localized: "notvm is up to date"),
                   String(localized: "notvm \(version.description) is the newest version."))
            buttons {
                Spacer()
                Button("OK") { close() }.prominent()
            }
        case .offered(let offer):
            offered(offer)
        case .downloading(let offer, let done):
            header(String(localized: "Downloading notvm \(offer.release.version.description)…"), amount(done, offer))
            bar(done)
            cancelButton
        case .verifying(let offer):
            header(String(localized: "Checking notvm \(offer.release.version.description)…"), String(localized: """
                Making sure it is signed by notvm’s developer and notarized by Apple.
                """))
            bar(nil)
            cancelButton
        case .installing(let offer):
            header(String(localized: "Installing notvm \(offer.release.version.description)…"),
                   String(localized: "notvm opens again when it is done."))
            bar(nil)
        case .installed(let release):
            header(String(localized: "notvm \(release.version.description) is installed"),
                   String(localized: "Quit notvm and open it again to use it."))
            buttons {
                Spacer()
                Button("Later") { close() }.actionButton(.glass).keyboardShortcut(.cancelAction)
                Button("Relaunch Now") { updater.relaunch() }.actionButton(.prominent)
            }
        case .failed(let message, let offer):
            failed(message, offer)
        }
    }

    @ViewBuilder private func offered(_ offer: Updater.Offer) -> some View {
        let release = offer.release
        header(String(localized: "notvm \(release.version.description) is available"), [
            have,
            release.published.map {
                String(localized: "Released \($0.formatted(date: .long, time: .omitted)).")
            } ?? "",
        ].filter { !$0.isEmpty }.joined(separator: " "))
        notes(release.notes)
        // What the app can see now, and what only the last attempt to install found.
        let now = library.updateBlockers
        let blockers = now + updater.held.filter { $0 == .processes && offer.refusal == nil }
        if let refusal = offer.refusal {
            notice(refusal.message, symbol: "info.circle")
        } else {
            ForEach(Array(blockers.enumerated()), id: \.offset) { _, blocker in
                notice(blocker.message, symbol: "exclamationmark.triangle")
            }
        }
        buttons {
            Button("Skip This Version") {
                updater.skip()
                close()
            }
            .actionButton(.glass)
            Spacer()
            Button("Later") { close() }.actionButton(.glass).keyboardShortcut(.cancelAction)
            if offer.refusal != nil {
                Button("Open Release Page") {
                    openURL(release.page)
                    close()
                }
                .actionButton(.prominent)
            } else {
                // No Return for these: the window can open by itself, under someone's typing.
                Button("Install and Relaunch") { updater.install(library: library) }
                    .actionButton(.prominent)
                    .disabled(!now.isEmpty)
            }
        }
    }

    @ViewBuilder private func failed(_ message: String, _ offer: Updater.Offer?) -> some View {
        header(offer == nil ? String(localized: "Could not check for updates")
            : String(localized: "The update was not installed"), message)
        buttons {
            Button("Open Release Page") { openURL(offer?.release.page ?? UpdateAddresses.releases) }
                .actionButton(.glass)
            Spacer()
            Button("Close") { close() }.actionButton(.glass).keyboardShortcut(.cancelAction)
            Button("Try Again") {
                if offer == nil { updater.check(userInitiated: true) } else { updater.install(library: library) }
            }
            .actionButton(.prominent)
            // Trying an install again is one too.
            .keyboardShortcut(offer == nil ? .defaultAction : nil)
        }
    }

    private var cancelButton: some View {
        buttons {
            Spacer()
            Button("Cancel") { updater.cancel() }.actionButton(.glass).keyboardShortcut(.cancelAction)
        }
    }

    private func amount(_ done: Double, _ offer: Updater.Offer) -> String {
        let size = Int64(offer.release.size)
        let have = Int64(Double(size) * done).formatted(.byteCount(style: .file))
        return String(localized: "\(have) of \(size.formatted(.byteCount(style: .file)))")
    }

    private func header(_ title: String, _ detail: String) -> some View {
        HStack(alignment: .top, spacing: 16) {
            if let icon {
                Image(nsImage: icon).resizable().frame(width: 56, height: 56).accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader)
                Text(detail).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
    }

    private func notes(_ markdown: String) -> some View {
        let text = ReleaseNotesView(blocks: ReleaseNotes.blocks(markdown)).padding(14)
        return Group {
            // A picture cannot be made of a scroll view: it shows the top of the notes.
            if stillFrame {
                text.fixedSize(horizontal: false, vertical: true).frame(height: 250, alignment: .top).clipped()
            } else {
                ScrollView { text }.frame(height: 250)
            }
        }
        .background(Color(nsColor: .textBackgroundColor), in: .rect(cornerRadius: Corner.panel))
        .clipShape(.rect(cornerRadius: Corner.panel))
        .overlay(RoundedRectangle(cornerRadius: Corner.panel).strokeBorder(.separator))
        // A name for the box, without its taking the place of the words in it.
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Release notes")
    }

    private func notice(_ text: String, symbol: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: symbol).foregroundStyle(.orange)
            Text(text).font(.callout).fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }

    /// How far it has got; nil for what has no measure.
    @ViewBuilder private func bar(_ done: Double?) -> some View {
        if stillFrame {
            GeometryReader { space in
                Capsule().fill(.quaternary)
                Capsule().fill(Color.accentColor).frame(width: space.size.width * (done ?? 0.3))
            }
            .frame(height: 6)
        } else if let done {
            ProgressView(value: done)
        } else {
            ProgressView().progressViewStyle(.linear)
        }
    }

    private func buttons(@ViewBuilder _ content: () -> some View) -> some View {
        GlassEffectContainer(spacing: 8) { HStack(spacing: 8, content: content) }
            .controlSize(.large)
            .padding(.top, 4)
    }
}

/// Says when the window it is in closes. A window that closes does not take the views in it away, so nothing else
/// would tell them.
private struct CloseProbe: NSViewRepresentable {
    let closed: () -> Void

    final class Probe: NSView {
        var closed: (() -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            let center = NotificationCenter.default
            center.removeObserver(self, name: NSWindow.willCloseNotification, object: nil)
            if let window {
                center.addObserver(self, selector: #selector(windowWillClose), name: NSWindow.willCloseNotification,
                                   object: window)
            }
        }

        @objc private func windowWillClose(_: Notification) { closed?() }
    }

    func makeNSView(context: Context) -> Probe { Probe() }

    func updateNSView(_ probe: Probe, context: Context) { probe.closed = closed }
}

private extension Button {
    /// The one Return presses.
    func prominent() -> some View {
        actionButton(.prominent).keyboardShortcut(.defaultAction)
    }
}

/// The question, put once, about checking by itself.
struct UpdateQuestion: View {
    var icon: NSImage? = NSApp?.applicationIconImage
    let answer: (Bool) -> Void

    var body: some View {
        VStack(spacing: 12) {
            if let icon {
                Image(nsImage: icon).resizable().frame(width: 64, height: 64).accessibilityHidden(true)
            }
            Text("Check for updates automatically?").font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader)
            Text("""
                Once a day at most, notvm would ask GitHub for its newest release. It is one anonymous request, and \
                nothing else is sent. Nothing is installed without your say.
                """)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            GlassEffectContainer(spacing: 8) {
                HStack(spacing: 8) {
                    Button("Don’t Check") { answer(false) }.actionButton(.glass).keyboardShortcut(.cancelAction)
                    // Nor is the question, which also comes by itself, answered yes by Return.
                    Button("Check Automatically") { answer(true) }.actionButton(.prominent)
                }
            }
            .controlSize(.large)
            .padding(.top, 6)
            Text("You can change this in Settings.").font(.callout).foregroundStyle(.secondary)
        }
        .padding(28)
        .frame(width: 420)
    }
}

/// On the main window: asks, once, about checking by itself, and starts the checks if the answer was yes.
struct UpdatePrompts: ViewModifier {
    var updater = Updater.shared
    @Environment(Library.self) private var library
    @Environment(\.openWindow) private var openWindow
    @State private var asking = false

    func body(content: Content) -> some View {
        content
            .task {
                updater.start(library: library) { openWindow(id: Updater.windowID) }
                // Once the window has settled, and once whatever else it has to show has been seen to.
                while updater.automatic == nil && updater.welcomed {
                    do { try await Task.sleep(for: .seconds(2)) } catch { return }
                    let sheetOpen = NSApp.windows.contains { $0.attachedSheet != nil }
                    guard updater.mayAsk(library, sheetOpen: sheetOpen) else { continue }
                    asking = true
                    return
                }
            }
            .sheet(isPresented: $asking) {
                UpdateQuestion { on in
                    asking = false
                    updater.setAutomatic(on)
                }
            }
    }
}

/// The Settings section about updates.
struct UpdateSettings: View {
    /// What checking sends, said where it can be turned on.
    static let promise = String(localized: """
        A check asks GitHub for the newest release of notvm: one anonymous request, with nothing else sent. It happens \
        by itself at most once a day, and nothing is installed without your say.
        """)

    var body: some View {
        Section {
            UpdateSettingsRows()
        } header: {
            Text("Updates")
        } footer: {
            Text(Self.promise)
        }
    }
}

struct UpdateSettingsRows: View {
    var updater = Updater.shared
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Toggle("Check for updates automatically",
               isOn: Binding(get: { updater.automatic == true }, set: { updater.setAutomatic($0) }))
        LabeledContent {
            Button("Check Now") {
                openWindow(id: Updater.windowID)
                updater.check(userInitiated: true)
            }
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: updater.current.map { "notvm \($0.description)" } ?? "notvm")
                Text(updater.lastChecked.map {
                    String(localized: "Last checked \($0.formatted(date: .abbreviated, time: .shortened))")
                } ?? String(localized: "Not checked yet"))
                .font(.callout)
                .foregroundStyle(.secondary)
            }
        }
    }
}
