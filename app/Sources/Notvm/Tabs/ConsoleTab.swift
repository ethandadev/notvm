import SwiftUI
import UniformTypeIdentifiers

/// The Console part of a machine's page.
extension MachineView {
    /// What the console view has room for: the window less the header, the tabs and the controls.
    private var consoleHeight: CGFloat { max(200, pageHeight - 430) }

    @ViewBuilder var consoleTab: some View {
        let full = library.consoles[machine.id] ?? ""
        let text = ConsoleText.visible(full, after: clearedTail)
        Section {
            Group {
                if !text.isEmpty {
                    ScrollView {
                        Text(text)
                            .font(.system(.caption, design: .monospaced))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    // Opens at the end and follows what is printed, unless that is turned off. A short one starts at
                    // the top.
                    .defaultScrollAnchor(.bottom, for: .initialOffset)
                    .defaultScrollAnchor(followsConsole ? .bottom : nil, for: .sizeChanges)
                    .defaultScrollAnchor(.top, for: .alignment)
                } else {
                    ContentUnavailableView {
                        if full.isEmpty {
                            Label("Nothing yet", systemImage: "terminal")
                        } else {
                            Label("View cleared", systemImage: "terminal")
                        }
                    } description: {
                        if !full.isEmpty {
                            Text("New messages appear here. The log keeps everything.")
                        } else if machine.hasControls {
                            Text("Start-up messages from the machine appear here; its screen is in its own window.")
                        } else {
                            Text("Messages about the machine appear here; its screen is in its own window.")
                        }
                    }
                }
            }
            // The full width of the row, or the words with nothing yet would sit to one side of it.
            .frame(maxWidth: .infinity)
            .frame(height: consoleHeight)
            // One that is off shows what it printed last time.
            .task(id: machine.id) { library.loadConsole(machine.id) }
            // A macOS machine reads nothing typed here.
            if machine.hasControls {
                TextField("Type into the serial console", text: $typed, prompt: Text("Press Return to send"))
                    .labelsHidden()
                    .font(.system(.body, design: .monospaced))
                    .disabled(!library.hasConsole(machine.id))
                    .onSubmit {
                        library.type(typed, into: machine.id)
                        typed = ""
                    }
            }
            let noLog = library.consoles[machine.id] == nil
            HStack(spacing: 8) {
                // A checkbox: a switch ends up floating in the middle of the row, beside the count.
                Toggle("Follow new messages", isOn: $followsConsole)
                    .toggleStyle(.checkbox)
                    .help("Keeps the view at the newest message. Off, it stays where you scrolled to.")
                Spacer()
                Text("\(ConsoleText.lineCount(text)) lines").foregroundStyle(.secondary).monospacedDigit().lineLimit(1)
                Button("Copy All", systemImage: "doc.on.doc") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                    Notices.shared.post(String(localized: "Messages copied"), symbol: "doc.on.doc")
                }
                .disabled(noLog || text.isEmpty)
                Menu {
                    Button("Clear View", systemImage: "eraser") { clearedTail = ConsoleText.tail(of: full) }
                        .help("Hides what has been printed so far. The log file keeps it.")
                        .disabled(noLog || text.isEmpty)
                    Divider()
                    Group {
                        Button("Save Log As…", systemImage: "square.and.arrow.down") { saveLog() }
                        Button("Show Log in Finder", systemImage: "doc.text.magnifyingglass") {
                            reveal(library.log(of: machine.id))
                        }
                    }
                    .disabled(noLog)
                } label: {
                    Label { Text("More for the log") } icon: { Image.roundMenuDots }.labelStyle(.iconOnly)
                }
                .menuStyle(.button)
                .menuIndicator(.hidden)
                .buttonBorderShape(.circle)
                .fixedSize()
                .help("More for the log")
                .accessibilityLabel("More for the log")
            }
        }
    }

    /// Ask where to save a copy of the machine's log, then copy it there.
    private func saveLog() {
        let source = library.log(of: machine.id)
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.log, .plainText]
        panel.nameFieldStringValue = "\(machine.name) \(Date.now.formatted(.iso8601.year().month().day())).log"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            // The panel has already asked about replacing a file that is there.
            if FileManager.default.fileExists(atPath: url.path) { try FileManager.default.removeItem(at: url) }
            try FileManager.default.copyItem(at: source, to: url)
        } catch {
            library.problem = String(localized: "Could not save the log: \(error.localizedDescription)")
        }
    }
}

/// What the console view shows, and how it is cut: the console is the end of a log, and "Clear View" hides what was
/// there by remembering where it ended.
enum ConsoleText {
    private static let tailLength = 300

    /// The last of `full`, enough to find again in what follows it.
    static func tail(of full: String) -> String { String(full.suffix(tailLength)) }

    /// What came after `tail` in `full`. Everything, where the tail is not there (a new run, or a log that has since
    /// moved on by more than the view holds).
    static func visible(_ full: String, after tail: String) -> String {
        guard !tail.isEmpty else { return full }
        guard let found = full.range(of: tail, options: .backwards) else { return full }
        return String(full[found.upperBound...])
    }

    static func lineCount(_ text: String) -> Int {
        text.split(whereSeparator: \.isNewline).count
    }
}
