import SwiftUI
import UniformTypeIdentifiers

/// Makes a report with `notvm report`, and opens a bug report on GitHub filled in with what it says. The app sends
/// nothing itself: the address opens in the browser, and the report is attached there by hand.
struct ReportView: View {
    /// What the sheet starts with, so that a picture of any moment of it can be drawn.
    struct Preset {
        var what = ""
        var made: MadeReport?
        var working = false
        var failure: String?
        /// Draw the sheet's buttons under it, as a picture has no window to put them in.
        var drawsButtons = false
        /// As tall as all that is in it, as a picture cannot be scrolled.
        var whole = false
    }

    /// A file of a report.
    struct Item: Identifiable, Equatable {
        let name: String
        let size: Int
        var id: String { name }
    }

    /// A field of GitHub's form.
    struct Field: Identifiable, Equatable {
        let label: String
        let value: String
        var id: String { label }
        var lines: Int { value.split(separator: "\n", omittingEmptySubsequences: false).count }
        /// Too much to stand beside its name.
        var long: Bool { lines > 1 || value.count > 60 }
    }

    @Environment(Library.self) private var library
    @Environment(\.dismiss) private var dismiss
    @AppStorage(Settings.debugLog) private var debugLog = false
    private let request: ReportRequest
    private let thrownAway: Machine?
    private let drawsButtons: Bool
    private let whole: Bool

    @State private var what: String
    /// The machine picked, once one has been; `.some(nil)` is none.
    @State private var picked: UUID??
    @State private var include = Set(ReportPart.allCases)
    /// As the user left it, or nil to go by the machine: on for a hidden one.
    @State private var madeUpHidden: Bool?
    @State private var screenshot = false
    @State private var made: MadeReport?
    /// Whether the files of what was made are listed.
    @State private var listed: Bool
    @State private var working: Bool
    @State private var failure: String?
    /// Making or zipping a report, which comes to nothing if the sheet goes first.
    @State private var task: Task<Void, Never>?
    /// When the app was last come back to: files of the report may have been removed meanwhile.
    @State private var returned = Date.distantPast

    init(request: ReportRequest, preset: Preset = .init()) {
        self.request = request
        thrownAway = request.thrownAway
        (drawsButtons, whole) = (preset.drawsButtons, preset.whole)
        _what = State(initialValue: preset.what)
        _made = State(initialValue: preset.made)
        _listed = State(initialValue: preset.whole)
        _working = State(initialValue: preset.working)
        _failure = State(initialValue: preset.failure)
    }

    private var bug: Bool { request.mode == .bug }

    private var machine: Machine? {
        if request.kept != nil { return thrownAway }
        // What was picked, "None" included, and until then the one asked for or selected.
        let id = picked ?? (request.machine ?? library.selected?.id)
        return library.machines.first { $0.id == id }
    }

    private var hideMadeUp: Bool { madeUpHidden ?? (machine?.hidden == true) }

    private var options: ReportOptions {
        var options = ReportOptions(machine: machine?.id, include: include)
        options.hideMadeUp = machine != nil && hideMadeUp
        options.screenshot = machine != nil && screenshot
        if bug { options.description = what.trimmingCharacters(in: .whitespacesAndNewlines) }
        return options
    }

    var body: some View {
        Form {
            if let made {
                result(made)
            } else {
                question
            }
        }
        .formStyle(.grouped)
        .frame(width: 460)
        // What is made is long, and scrolls.
        .frame(height: made == nil || whole ? nil : 560)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { backButton }
            ToolbarItem(placement: .confirmationAction) { confirmButton }
        }
        .safeAreaInset(edge: .bottom) {
            if drawsButtons {
                GlassEffectContainer(spacing: 8) {
                    HStack(spacing: 8) {
                        Spacer()
                        backButton.actionButton(.glass)
                        confirmButton.actionButton(.prominent)
                    }
                }
                .controlSize(.large)
                .padding(12)
                .background(Color(nsColor: .windowBackgroundColor))
                // Only ever in a picture, where real glass draws nothing and takes the rest of the picture with it.
                .environment(\.stillFrame, true)
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            returned = .now
        }
        .onDisappear {
            task?.cancel()
            library.discardKept(request.kept)
        }
    }

    @ViewBuilder private var backButton: some View {
        if made == nil {
            Button("Cancel") { dismiss() }
        } else {
            Button("Back") { made = nil }
                .disabled(working)
        }
    }

    @ViewBuilder private var confirmButton: some View {
        if let made {
            Button("Open an Issue on GitHub") { openIssue(made) }
                .disabled(working || made.issue == nil)
        } else if bug {
            // With Command, so that it is not the sheet's default button: that takes Return even from an editor, and
            // Return in What happened? starts a new line.
            Button("Make Report", action: make)
                .keyboardShortcut(.return, modifiers: .command)
                .disabled(working)
        } else {
            Button("Save Report…", action: save)
                .disabled(working)
        }
    }

    // MARK: - What to put in it

    @ViewBuilder private var question: some View {
        Section {
            if bug {
                // Its name above it: beside it, as a form has it, what is written would be set against the far edge.
                VStack(alignment: .leading, spacing: 6) {
                    Text("What happened?").accessibilityHidden(true)
                    TextEditor(text: $what)
                        .font(.body)
                        .scrollContentBackground(.hidden)
                        .frame(height: 80)
                        .overlay(alignment: .topLeading) {
                            if what.isEmpty {
                                Text("What you did, what you expected, and what happened instead")
                                    .foregroundStyle(.tertiary)
                                    .padding(.leading, 5)
                                    .allowsHitTesting(false)
                            }
                        }
                        .accessibilityLabel("What happened?")
                }
            }
            if request.kept != nil {
                LabeledContent("Machine", value: String(localized: "Thrown away"))
            } else {
                Picker("Machine", selection: chosen) {
                    Text("None").tag(UUID?.none)
                    ForEach(library.machines) { Text($0.name).tag(UUID?.some($0.id)) }
                }
            }
        } header: {
            bug ? Text("Report a Bug") : Text("Collect Diagnostics")
        }
        Section {
            if machine != nil {
                Toggle("Machine settings", isOn: part(.settings))
                Toggle("The machine’s log", isOn: part(.log))
                // Part of the log, and so not in a report without it.
                Toggle("Serial console (what the system inside printed)", isOn: Binding {
                    include.contains(.log) && include.contains(.serial)
                } set: { part(.serial).wrappedValue = $0 })
                    .disabled(!include.contains(.log))
                    .padding(.leading, 16)
            }
            Toggle("notvm’s crash reports", isOn: part(.crashes))
            Toggle("macOS crash reports for notvm", isOn: part(.systemCrashes))
            Toggle("macOS log lines about notvm (last hour)", isOn: part(.systemLog))
            if machine != nil {
                Toggle("A picture of the machine’s screen", isOn: $screenshot)
            }
        } header: {
            Text("In the report")
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                Text("Versions and facts about this Mac are always included. Your home folder, names, this Mac’s serial number, real network addresses, Wi-Fi names and email addresses are taken out. Nothing is sent.")
                Text("No filter is perfect, and what the system inside printed can name anything. Look through the report before you share it.")
                if screenshot, machine != nil {
                    Text("Nothing is taken out of the picture of the screen.")
                }
                // Only for one there is still a page of, with a debug log to turn on.
                if let machine, request.kept == nil, machine.system != .macos,
                   machine.advanced.debugLog != true, !debugLog {
                    Text("If it keeps happening, turn on Debug log on the machine’s Advanced tab and make it happen again first.")
                }
            }
        }
        // By itself, as it takes something out where every other switch puts something in.
        if machine != nil {
            Section {
                Toggle("Also hide the serial numbers and MAC addresses notvm made up",
                       isOn: Binding { hideMadeUp } set: { madeUpHidden = $0 })
            }
        }
        progress
    }

    private var chosen: Binding<UUID?> {
        Binding { machine?.id } set: {
            picked = .some($0)
            // Goes by the new machine again.
            madeUpHidden = nil
        }
    }

    private func part(_ part: ReportPart) -> Binding<Bool> {
        Binding { include.contains(part) } set: { on in
            if on { include.insert(part) } else { include.remove(part) }
        }
    }

    @ViewBuilder private var progress: some View {
        if working {
            Section {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Group {
                        if made == nil {
                            Text("Making the report. Reading the Mac’s log can take half a minute.")
                        } else {
                            Text("Zipping the report.")
                        }
                    }
                    .foregroundStyle(.secondary)
                }
            }
        }
        if let failure {
            Section {
                WarningLabel(text: failure, failed: true).font(.callout).textSelection(.enabled)
            }
        }
    }

    // MARK: - What was made

    @ViewBuilder private func result(_ made: MadeReport) -> some View {
        // Read, so that the files are looked at again.
        let _ = returned
        // First, where it is seen without scrolling: the button that opens the page is always in sight.
        Section {
            VStack(alignment: .leading, spacing: 6) {
                if made.issue != nil {
                    Text("Opening the page sends the filled-in text to GitHub. Then drag the zip that Finder shows into Diagnostics report.")
                }
                Text("Issues are public. Look through the files first; delete any you would rather not send.")
            }
        }
        Section("Report") {
            let items = Self.items(in: made.folder)
            DisclosureGroup(isExpanded: $listed) {
                ForEach(items) { item in
                    LabeledContent(item.name, value: Int64(item.size).formatted(.byteCount(style: .file)))
                }
            } label: {
                LabeledContent("Files", value: items.count.formatted())
            }
            Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([made.folder]) }
        }
        Section("Summary") {
            listing((try? String(contentsOf: made.folder.appendingPathComponent("summary.txt"), encoding: .utf8)) ?? "",
                    height: 110)
        }
        if let issue = made.issue {
            Section("Filled in on GitHub") {
                ForEach(Self.fields(of: issue), content: row)
            }
        }
        progress
    }

    /// What a program printed: all of it, in a box of its own that scrolls.
    private func listing(_ text: String, height: CGFloat) -> some View {
        ScrollView {
            Text(text)
                .font(.system(.caption, design: .monospaced))
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(height: height)
    }

    @ViewBuilder private func row(_ field: Field) -> some View {
        if field.long {
            // Under its name: beside it, as a form has a value, a list would be set against the far edge line by line.
            VStack(alignment: .leading, spacing: 6) {
                Text(field.label)
                if field.lines > 8 {
                    listing(field.value, height: 120)
                } else {
                    Text(field.value)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        } else {
            LabeledContent(field.label) { Text(field.value).textSelection(.enabled) }
        }
    }

    /// The files of a report and their sizes, the summary first.
    static func items(in folder: URL) -> [Item] {
        let files = FileManager.default
        let names = (try? files.subpathsOfDirectory(atPath: folder.path)) ?? []
        return names.sorted { ($0 == "summary.txt" ? "" : $0) < ($1 == "summary.txt" ? "" : $1) }.compactMap { name in
            let attributes = try? files.attributesOfItem(atPath: folder.appendingPathComponent(name).path)
            guard attributes?[.type] as? FileAttributeType == .typeRegular, let size = attributes?[.size] as? Int,
                  !URL(fileURLWithPath: name).lastPathComponent.hasPrefix(".") else { return nil }
            return Item(name: name, size: size)
        }
    }

    /// What GitHub's form is filled in with, from the address, under the names the form gives its fields.
    static func fields(of issue: URL) -> [Field] {
        let labels = [
            "title": String(localized: "Title"), "what-happened": String(localized: "What happened"),
            "version": String(localized: "notvm version"), "macos": String(localized: "macOS version"),
            "mac": String(localized: "Mac"), "guest": String(localized: "System in the machine"),
            "how": String(localized: "Started from"), "settings": String(localized: "Machine settings or command line"),
        ]
        let items = URLComponents(url: issue, resolvingAgainstBaseURL: false)?.queryItems ?? []
        return items.compactMap { item in
            // The template says which form, not what goes in it.
            guard item.name != "template", let value = item.value, !value.isEmpty else { return nil }
            return Field(label: labels[item.name] ?? item.name, value: value)
        }
    }

    // MARK: - Making it

    private func make() {
        (working, failure) = (true, nil)
        let (options, kept) = (options, request.kept)
        task = Task {
            do {
                let report = try await library.makeReport(options, to: Support.newReport(), kept: kept, issueURL: true)
                if Task.isCancelled {
                    try? FileManager.default.removeItem(at: report.folder)
                } else {
                    made = report
                }
            } catch {
                failure = error.localizedDescription
            }
            working = false
        }
    }

    private func save() {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "notvm-report-\(Support.stamp()).zip"
        panel.allowedContentTypes = [.zip]
        guard panel.runModal() == .OK, let file = panel.url else { return }
        (working, failure) = (true, nil)
        let (options, kept) = (options, request.kept)
        task = Task {
            do {
                if try await library.saveReport(options, as: file, kept: kept) {
                    NSWorkspace.shared.activateFileViewerSelecting([file])
                    dismiss()
                }
            } catch {
                failure = error.localizedDescription
            }
            working = false
        }
    }

    private func openIssue(_ made: MadeReport) {
        (working, failure) = (true, nil)
        task = Task {
            do {
                // Zipped now, so that what was taken out of the folder stays out.
                let zip = try await Library.zip(report: made.folder)
                guard !Task.isCancelled else { return }
                if let issue = made.issue { NSWorkspace.shared.open(issue) }
                NSWorkspace.shared.activateFileViewerSelecting([zip])
                dismiss()
            } catch {
                failure = error.localizedDescription
            }
            working = false
        }
    }
}
