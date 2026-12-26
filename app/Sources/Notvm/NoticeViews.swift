import AppKit
import SwiftUI

/// One notice at the foot of the window. It stays while the pointer is over it.
struct NoticeRow: View {
    let notice: Notice
    private let notices = Notices.shared
    @State private var share = ShareSheet()
    /// The button of this notice that has the keyboard, which keeps the notice as the pointer does.
    @FocusState private var focused: String?

    var body: some View {
        HStack(spacing: 8) {
            if let picture = notice.picture {
                thumbnail(picture)
            } else {
                Image(systemName: notice.symbol).foregroundStyle(.secondary).accessibilityHidden(true)
            }
            // In full: some say what to do next, which must not be cut out of the middle.
            Text(notice.text).lineLimit(3).truncationMode(.middle).fixedSize(horizontal: false, vertical: true)
                // Set apart from the buttons, which stand closer to one another.
                .padding(.trailing, notice.file == nil && notice.actions.isEmpty ? 0 : 4)
            // Bordered, not glass: the notice they are on is glass already.
            if let file = notice.file {
                Button("Share") { share.show(file, for: notice.id) }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .fixedSize()
                    .background(ShareAnchor(sheet: share))
                    .focused($focused, equals: "share")
                    .help("Send the picture to another app or device")
            }
            ForEach(notice.actions, id: \.title) { action in
                Button(action.title) { notices.perform(notice, action) }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .fixedSize()
                    .focused($focused, equals: "action " + action.title)
            }
            // The size is the label's own: a frame round a plain button does not widen what it answers to.
            Button { notices.dismiss(notice.id) } label: {
                Image(systemName: "xmark").frame(width: 20, height: 20).contentShape(.circle)
            }
                .accessibilityLabel("Dismiss")
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .font(.caption)
                .focused($focused, equals: "dismiss")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, notice.picture == nil ? 9 : 7)
        // A capsule for one line, and still a tidy shape for three.
        .floatingGlass(RoundedRectangle(cornerRadius: Corner.notice, style: .circular))
        // Here, so that they are capsules wherever the notice is hosted.
        .buttonBorderShape(.capsule)
        .onHover { over in
            if over { notices.hold(notice.id, for: .pointer) } else { notices.release(notice.id, for: .pointer) }
        }
        .onChange(of: focused) { _, button in
            if button != nil { notices.hold(notice.id, for: .keyboard) } else { notices.release(notice.id, for: .keyboard) }
        }
        .accessibilityElement(children: .contain)
    }

    private func thumbnail(_ picture: NSImage) -> some View {
        Image(nsImage: picture)
            .resizable()
            .interpolation(.high)
            .aspectRatio(contentMode: .fit)
            .frame(maxWidth: 64, maxHeight: 40)
            .clipShape(.rect(cornerRadius: Corner.inner))
            .overlay { RoundedRectangle(cornerRadius: Corner.inner).strokeBorder(.separator) }
            .onDrag { notice.file.flatMap { NSItemProvider(contentsOf: $0) } ?? NSItemProvider() }
            .help("Drag the picture to where you want it")
            .accessibilityLabel("Picture of the screen")
    }
}

/// The system's sheet of places to send a file to, which keeps the notice that offered it while it is open.
@MainActor
final class ShareSheet: NSObject, @preconcurrency NSSharingServicePickerDelegate {
    weak var anchor: NSView?
    private var notice: UUID?
    /// The files handed to a service, which may still be reading them after their notice has gone.
    private(set) static var sent: Set<URL> = []
    private var file: URL?

    func show(_ file: URL, for notice: UUID) {
        guard let anchor else { return }
        (self.file, self.notice) = (file, notice)
        Notices.shared.hold(notice, for: .sharing)
        let picker = NSSharingServicePicker(items: [file])
        picker.delegate = self
        picker.show(relativeTo: anchor.bounds, of: anchor, preferredEdge: .maxY)
    }

    func sharingServicePicker(_ sharingServicePicker: NSSharingServicePicker, didChoose service: NSSharingService?) {
        if service != nil, let file { Self.sent.insert(file) }
        if let notice { Notices.shared.release(notice, for: .sharing) }
    }
}

/// A view of AppKit's where the sheet opens from.
private struct ShareAnchor: NSViewRepresentable {
    let sheet: ShareSheet

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        sheet.anchor = view
        return view
    }

    func updateNSView(_ view: NSView, context: Context) { sheet.anchor = view }
}

/// A banner at the top of a machine's page: a symbol, what there is to say, what can be done about it and a way to put
/// it away.
struct PageBanner<Words: View, Actions: View>: View {
    let symbol: String
    let color: Color
    var symbolFont: Font?
    /// Changing it bounces the symbol.
    var bounces = 0
    var dismiss: (() -> Void)?
    @ViewBuilder let words: Words
    @ViewBuilder let actions: Actions

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: symbol)
                .font(symbolFont)
                .foregroundStyle(color)
                .symbolEffect(.bounce, value: bounces)
                .accessibilityHidden(true)
            words.frame(maxWidth: .infinity, alignment: .leading)
            actions
            if let dismiss {
                Button(action: dismiss) {
                    Image(systemName: "xmark").font(.caption.weight(.semibold))
                        .frame(width: 20, height: 20)
                        .contentShape(.circle)
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .help("Dismiss")
                .accessibilityLabel("Dismiss")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(.quaternary.opacity(0.6), in: .rect(cornerRadius: Corner.panel))
        .contrastEdge(.rect(cornerRadius: Corner.panel))
        .buttonBorderShape(.capsule)
        .accessibilityElement(children: .contain)
    }
}
