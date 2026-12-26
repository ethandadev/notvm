import SwiftUI

/// Files dropped anywhere on the page of a running machine go into it. While the machine is off, a drop means what it
/// does on the rest of the window.
struct MachinePageDrop: ViewModifier {
    @Environment(Library.self) private var library
    @Environment(\.accessibilityReduceMotion) private var still
    let machine: Machine
    @State private var dropping = false
    /// An image that was dropped, while it is asked whether it was meant for this machine or for a new one.
    @State private var asked: URL?

    private var running: Bool { library.running.contains(machine.id) }
    private var takes: Bool { running && machine.hasControls }

    func body(content: Content) -> some View {
        content
            .dropDestination(for: URL.self) { urls, _ in
                guard running else { return library.accept(urls) }
                // A link is refused, so that it goes back to where it was dragged from.
                guard urls.contains(where: \.isFileURL) else { return false }
                if machine.hasControls, Library.mayBeForNewMachine(urls) {
                    asked = urls.first
                } else {
                    library.send(urls, to: machine.id)
                }
                return true
            } isTargeted: { dropping = $0 && takes }
            .overlay {
                if dropping {
                    DropHighlight(words: String(localized: "Drop to send to “\(machine.name)”")).transition(.opacity)
                }
            }
            .animation(.fade, value: dropping)
            .confirmationDialog(
                "What is “\(asked?.lastPathComponent ?? "")” for?",
                isPresented: Binding(get: { asked != nil }, set: { if !$0 { asked = nil } }),
                presenting: asked
            ) { image in
                Button("Send It to “\(machine.name)”") { library.send([image], to: machine.id) }
                Button("Make a New Machine with It") { _ = library.accept([image]) }
            } message: { _ in
                Text("It can go into the running machine as a file, or start a machine of its own.")
            }
    }
}

/// The dashed outline over what dragged files would go into.
struct DropHighlight: View {
    /// What letting go of them does.
    let words: String

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: Corner.panel).fill(.tint.opacity(0.08))
            RoundedRectangle(cornerRadius: Corner.panel).strokeBorder(.tint, style: StrokeStyle(lineWidth: 2, dash: [6]))
            Label(words, systemImage: "arrow.down.doc")
                .font(.headline)
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .glassEffect(.regular, in: .capsule)
        }
        .padding(8)
        .allowsHitTesting(false)
    }
}
