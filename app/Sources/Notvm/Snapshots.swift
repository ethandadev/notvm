import SwiftUI

/// The saved states of a machine's disk. Saving and going back need the machine to be off.
struct SnapshotsView: View {
    @Environment(Library.self) private var library
    let machine: Machine
    @State private var name = ""
    @State private var restoring: String?
    @State private var deleting: String?
    /// When each was made, read from its name or its file.
    @State private var dates: [String: Date] = [:]
    /// Which each was taken from, and which the disk comes from now.
    @State private var parents: [String: String] = [:]
    @State private var current: String?
    @State private var notes: [String: String] = [:]
    /// What the command line can change about a snapshot: an older one can do neither, and neither is offered.
    @State private var edits: SnapshotEdits = []
    @State private var renaming: String?
    @State private var noting: String?
    @State private var typed = ""
    @AppStorage(Settings.snapshotLayout) private var layout = Layout.list
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    enum Layout: String, CaseIterable, Identifiable {
        case list, timeline, tree
        var id: String { rawValue }
    }

    private var running: Bool { library.running.contains(machine.id) }
    private var locked: Bool { running || library.busy.contains(machine.id) }
    /// Said as the help of what cannot be done now.
    private var lockedHelp: LocalizedStringKey {
        running ? "Shut down the machine to take, restore or delete snapshots." : "Wait until the machine’s disk is free."
    }
    private var names: [String] { SnapshotOrder.newestFirst(library.snapshots[machine.id] ?? [], dates: dates) }
    /// The snapshot last restored, if it is still there.
    private var restored: String? {
        UserDefaults.standard.string(forKey: SnapshotOrder.restoredKey(machine.id))
            .flatMap { names.contains($0) ? $0 : nil }
    }
    private var suggestion: String {
        SnapshotOrder.suggestedName(now: .now, existing: names)
    }

    var body: some View {
        Section("Snapshots") {
            if library.running.contains(machine.id) {
                Text("Shut down the machine to take, restore or delete snapshots.")
                    .font(.caption).foregroundStyle(.secondary)
                // All of it in one step, for a machine that keeps what it does.
                if library.offersRestart(machine) {
                    Button("Shut Down, Snapshot and Start Again…", systemImage: "camera") {
                        library.restartAsked = Restart.Request(machine: machine.id, snapshot: true)
                    }
                    .disabled(!library.canRestart(machine))
                    .help("Asks first. The machine is shut down, a snapshot of its disk is taken, and it is started again.")
                }
            }
            if library.isSuspended(machine) {
                Text("A snapshot of a suspended machine holds its disk only, as after cutting the power.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if library.snapshots[machine.id]?.isEmpty == true {
                Text("No snapshots yet. A snapshot keeps the disk as it is now, so you can go back to it.")
                    .foregroundStyle(.secondary)
            }
            if names.count > 1 {
                Picker("Show snapshots as", selection: $layout.animation(reduceMotion ? nil : .flow)) {
                    Text("List").tag(Layout.list)
                    Text("Timeline").tag(Layout.timeline)
                    Text("Tree").tag(Layout.tree)
                }
                .pickerStyle(.segmented)
                .accessibilityLabel("Show snapshots as")
            }
            if layout == .timeline, names.count > 1 {
                SnapshotTimeline(
                    names: names, dates: dates, pictures: library.snapshotPictures[machine.id] ?? [:],
                    restored: restored, locked: locked, restore: { restoring = $0 }, delete: { deleting = $0 },
                    edits: { AnyView(editActions($0)) })
            } else if layout == .tree, names.count > 1 {
                SnapshotTreeView(
                    names: names.reversed(), parents: parents, current: current, dates: dates,
                    pictures: library.snapshotPictures[machine.id] ?? [:], notes: notes) { actions($0) }
            } else {
                ForEach(names, id: \.self) { snapshot in row(snapshot) }
            }
            if let total = library.snapshotSizes[machine.id].map({ $0.values.reduce(0, +) }), total > 0 {
                Text("Together they take up to \(DiskSpace.capacity(total)). On this Mac’s file system a snapshot shares what the disk has not changed since, so they take less.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            HStack {
                TextField("Name", text: $name, prompt: Text("Optional name, like \(suggestion)"))
                    .labelsHidden()
                    .textFieldStyle(.roundedBorder)
                    .frame(maxWidth: 320)
                    .onSubmit(take)
                    .help("Leave it empty to use the suggested name.")
                Spacer()
                Button("Take Snapshot", action: take)
            }
            .disabled(locked)
            .help(locked ? lockedHelp : "")
        }
        .task { await library.loadSnapshots(machine) }
        .task { edits = await library.snapshotEdits() }
        // Again when the disk is free: going back to one changes where the disk comes from.
        .task(id: Read(names: library.snapshots[machine.id] ?? [], busy: library.busy.contains(machine.id))) {
            await read()
        }
        .onAppear {
            switch library.asked {
            case .restore(let name): restoring = name
            case .delete(let name): deleting = name
            case .rename(let name): (typed, renaming) = (name, name)
            default: break
            }
        }
        .alert("Rename the snapshot", isPresented: asked($renaming), presenting: renaming) { old in
            TextField("Name", text: $typed)
            Button("Rename") {
                let new = SnapshotEdits.name(typed)
                guard !new.isEmpty, new != old else { return }
                Task { await library.renameSnapshot(old, to: new, of: machine) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Letters, digits, dots, dashes and underscores. Spaces become dashes.")
        }
        .alert("Note on the snapshot", isPresented: asked($noting), presenting: noting) { name in
            TextField("Note", text: $typed)
            Button("Save") {
                Task {
                    await library.noteSnapshot(name, SnapshotEdits.note(typed), of: machine)
                    await read()
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Leave it empty to remove the note.")
        }
        .confirmationDialog(
            "Go back to “\(Self.title(of: restoring ?? ""))”?",
            isPresented: Binding(get: { restoring != nil }, set: { if !$0 { restoring = nil } })
        ) { [restoring] in
            Button("Restore") {
                guard let restoring else { return }
                UserDefaults.standard.set(restoring, forKey: SnapshotOrder.restoredKey(machine.id))
                Task { await library.snapshot("restore", restoring, of: machine) }
            }
        } message: {
            if library.isSuspended(machine) {
                Text("What the disk holds now is kept as a snapshot of its own. The saved state is discarded.")
            } else {
                Text("What the disk holds now is kept as a snapshot of its own.")
            }
        }
        .confirmationDialog(
            "Delete the snapshot “\(Self.title(of: deleting ?? ""))”?",
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })
        ) { [deleting] in
            Button("Delete", role: .destructive) {
                guard let deleting else { return }
                Task { await library.snapshot("delete", deleting, of: machine) }
            }
        } message: {
            Text("This cannot be undone.")
        }
    }

    private struct Read: Equatable {
        let names: [String]
        let busy: Bool
    }

    /// What is read from the snapshots' own files.
    private func read() async {
        let disk = machine.disk
        let listed = library.snapshots[machine.id] ?? []
        (dates, parents, current) = await Task.detached {
            (listed.reduce(into: [String: Date]()) { $0[$1] = SnapshotOrder.date(disk: disk, name: $1) },
             SnapshotTree.parents(disk: disk, names: listed), SnapshotTree.current(disk: disk, names: listed))
        }.value
        notes = await Task.detached { SnapshotTree.notes(disk: disk, names: listed) }.value
    }

    private func asked(_ name: Binding<String?>) -> Binding<Bool> {
        Binding(get: { name.wrappedValue != nil }, set: { if !$0 { name.wrappedValue = nil } })
    }

    /// Renaming and noting change no disk, so a running machine's snapshots take them too.
    @ViewBuilder private func editActions(_ name: String) -> some View {
        if edits.contains(.rename) {
            Button("Rename…") { (typed, renaming) = (name, name) }.disabled(library.activity[machine.id] != nil)
        }
        if edits.contains(.note) {
            Button(notes[name] == nil ? "Add a Note…" : "Edit the Note…") { (typed, noting) = (notes[name] ?? "", name) }
                .disabled(library.activity[machine.id] != nil)
        }
    }

    @ViewBuilder private func actions(_ name: String) -> some View {
        Button("Restore…") { restoring = name }.disabled(locked)
        editActions(name)
        Button("Delete…", role: .destructive) { deleting = name }.disabled(locked)
    }

    /// The snapshot `notvm snapshot restore` takes by itself is named in words, here and in the questions about it.
    nonisolated static func title(of snapshot: String) -> String {
        if snapshot == "before-restore" { return String(localized: "Before a restore") }
        if snapshot.hasPrefix("before-restore-"), let number = Int(snapshot.dropFirst("before-restore-".count)) {
            return String(localized: "Before a restore · \(String(number))")
        }
        return AutoSnapshots.title(of: snapshot) ?? snapshot
    }

    /// One snapshot, as a row of the list.
    private func row(_ snapshot: String) -> some View {
        let title = Self.title(of: snapshot)
        let date = dates[snapshot]
        // Not a LabeledContent, which sets the buttons level with the title rather than in the middle of the row.
        return HStack(spacing: Space.medium) {
            SnapshotThumbnail(image: library.snapshotPictures[machine.id]?[snapshot], title: title)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                if let note = notes[snapshot] {
                    Text(note).font(.caption).lineLimit(2).help(note)
                }
                if let date {
                    Text(SnapshotOrder.relative(date)).font(.caption).foregroundStyle(.secondary)
                        .help(SnapshotOrder.absolute(date))
                }
            }
            Spacer(minLength: Space.small)
            HStack(spacing: 8) {
                if let size = library.snapshotSizes[machine.id]?[snapshot] {
                    Text(DiskSpace.capacity(size)).monospacedDigit().foregroundStyle(.secondary)
                        .help("The most it takes. It shares what the disk has not changed since.")
                }
                if !edits.isEmpty {
                    Menu { editActions(snapshot) } label: {
                        Label { Text("Actions for \(title)") } icon: { Image.roundMenuDots }.labelStyle(.iconOnly)
                    }
                    .menuStyle(.button)
                    .menuIndicator(.hidden)
                    .buttonBorderShape(.circle)
                    .fixedSize()
                    .help("Rename it or write a note on it")
                }
                Button("Restore…") { restoring = snapshot }
                    .disabled(locked)
                    .help(locked ? lockedHelp : "Go back to this snapshot")
                    .accessibilityLabel("Restore \(title)")
                Button(role: .destructive) { deleting = snapshot } label: {
                    Label("Delete", systemImage: "trash").labelStyle(.iconOnly).frame(width: 16, height: 16)
                }
                .buttonBorderShape(.circle)
                .disabled(locked)
                .help(locked ? lockedHelp : "Delete this snapshot")
                .accessibilityLabel("Delete snapshot \(title)")
            }
        }
        .accessibilityElement(children: .contain)
    }

    /// Spaces become dashes; without a name, the suggested one is used.
    private func take() {
        guard !locked else { return }
        let typed = name.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: " ", with: "-")
        let wanted = typed.isEmpty ? suggestion : typed
        name = ""
        Task { await library.takeSnapshotAnnounced(of: machine, named: wanted) }
    }
}

/// A small picture of the machine's screen, as it was when the snapshot was made. Pressing it shows it larger.
struct SnapshotThumbnail: View {
    let image: NSImage?
    var size = CGSize(width: 64, height: 40)
    var title = ""
    @State private var enlarged = false

    var body: some View {
        if let image {
            Button { enlarged = true } label: {
                Image(nsImage: image)
                    .resizable().scaledToFit()
                    .frame(width: size.width, height: size.height)
                    .clipShape(.rect(cornerRadius: Corner.inner))
                    .overlay(RoundedRectangle(cornerRadius: Corner.inner).strokeBorder(.separator))
            }
            .buttonStyle(.plain)
            .help("Show the screen larger")
            .accessibilityLabel("The screen when the snapshot was taken")
            .accessibilityHint("Shows it larger")
            .popover(isPresented: $enlarged) {
                VStack(spacing: 8) {
                    Image(nsImage: image).resizable().scaledToFit().frame(maxWidth: 560, maxHeight: 400)
                        .clipShape(.rect(cornerRadius: Corner.inner))
                    if !title.isEmpty { Text(title).font(.callout).foregroundStyle(.secondary) }
                }
                .padding(12)
            }
        } else {
            // One taken before the machine had shown anything, or by the command line.
            Image(systemName: "photo")
                .foregroundStyle(.tertiary)
                .frame(width: size.width, height: size.height)
                .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: Corner.inner))
                .overlay(RoundedRectangle(cornerRadius: Corner.inner).strokeBorder(.separator))
                .help("No picture was kept with this snapshot")
                .accessibilityLabel("No picture of this snapshot")
        }
    }
}

/// The picture kept beside a snapshot: a PNG in a folder of its own inside the snapshots' folder, whose name starts
/// with a dot so that `notvm snapshot list` does not take it for a snapshot. It is a copy of the machine's last picture
/// of its screen; nothing is installed in or asked of the guest.
enum SnapshotPictures {
    static func folder(disk: String) -> URL {
        URL(fileURLWithPath: disk + ".snapshots").appendingPathComponent(".pictures")
    }

    static func file(disk: String, name: String) -> URL {
        folder(disk: disk).appendingPathComponent(name + ".png")
    }

    /// Copy `picture` to be `name`'s. False when there is no picture to copy or it cannot be kept.
    @discardableResult
    static func keep(_ picture: URL, disk: String, name: String) -> Bool {
        let manager = FileManager.default
        guard manager.fileExists(atPath: picture.path) else { return false }
        let target = file(disk: disk, name: name)
        do {
            try manager.createDirectory(at: folder(disk: disk), withIntermediateDirectories: true)
            try? manager.removeItem(at: target)
            try manager.copyItem(at: picture, to: target)
            return true
        } catch {
            return false
        }
    }

    static func image(disk: String, name: String) -> NSImage? {
        NSImage(contentsOf: file(disk: disk, name: name))
    }

    static func remove(disk: String, name: String) {
        try? FileManager.default.removeItem(at: file(disk: disk, name: name))
    }
}

/// What a snapshot can have changed about it, as far as the command line knows how.
struct SnapshotEdits: OptionSet, Sendable {
    let rawValue: Int
    static let rename = SnapshotEdits(rawValue: 1)
    static let note = SnapshotEdits(rawValue: 2)

    /// Told from what `notvm snapshot` says of itself.
    init(usage: String) {
        rawValue = (usage.contains("<disk> rename ") ? 1 : 0) | (usage.contains("<disk> note ") ? 2 : 0)
    }
    init(rawValue: Int) { self.rawValue = rawValue }

    /// A typed name as it is saved.
    static func name(_ typed: String) -> String {
        typed.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: " ", with: "-")
    }

    /// A typed note as it is saved: the command line takes one line, without tabs.
    static func note(_ typed: String) -> String {
        String(typed.map { $0.unicodeScalars.contains { $0.properties.generalCategory == .control } ? " " : $0 })
            .trimmingCharacters(in: .whitespaces)
    }
}

extension Library {
    /// Asked without arguments, the command line prints how it is used, to the error stream.
    func snapshotEdits() async -> SnapshotEdits {
        guard !stillLife else { return [.rename, .note] }
        guard let (_, out, err) = await Self.execute(binary, ["snapshot"]) else { return [] }
        return SnapshotEdits(usage: out + err)
    }

    func renameSnapshot(_ old: String, to new: String, of machine: Machine) async {
        guard activity[machine.id] == nil else { return }
        activity[machine.id] = String(localized: "Renaming snapshot…")
        let done = await snapshotTool([machine.disk, "rename", old, new]) != nil
        // The command line takes the picture along; what the app itself remembers of the name is its own to move.
        let key = SnapshotOrder.restoredKey(machine.id)
        if done, UserDefaults.standard.string(forKey: key) == old { UserDefaults.standard.set(new, forKey: key) }
        await loadSnapshots(machine)
        activity[machine.id] = nil
    }

    /// An empty `text` takes the note off.
    func noteSnapshot(_ name: String, _ text: String, of machine: Machine) async {
        _ = await snapshotTool([machine.disk, "note", name, text])
    }
}
