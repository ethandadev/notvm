import SwiftUI

/// The saved states of a machine's disk. Saving and going back need the machine to be off.
struct SnapshotsView: View {
    @Environment(Library.self) private var library
    let machine: Machine
    @State private var name = ""
    @State private var restoring: String?
    @State private var deleting: String?

    private var locked: Bool { library.running.contains(machine.id) || library.busy.contains(machine.id) }

    var body: some View {
        Section("Snapshots") {
            if library.running.contains(machine.id) {
                Text("Shut down the machine to take, restore or delete snapshots.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if library.isSuspended(machine) {
                Text("A snapshot of a suspended machine holds its disk only, as after cutting the power.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if library.snapshots[machine.id]?.isEmpty == true {
                Text("No snapshots yet. A snapshot keeps the disk as it is now, so you can go back to it.")
                    .foregroundStyle(.secondary)
            }
            ForEach(library.snapshots[machine.id] ?? [], id: \.self) { snapshot in
                let title = Self.title(of: snapshot)
                LabeledContent(title) {
                    if let size = library.snapshotSizes[machine.id]?[snapshot] {
                        Text(DiskSpace.capacity(size)).monospacedDigit().foregroundStyle(.secondary)
                            .help("The most it takes. It shares what the disk has not changed since.")
                    }
                    Button("Restore…") { restoring = snapshot }
                        .accessibilityLabel("Restore \(title)")
                    Button("Delete", systemImage: "trash", role: .destructive) { deleting = snapshot }
                        .labelStyle(.iconOnly)
                        .help("Delete this snapshot")
                        .accessibilityLabel("Delete snapshot \(title)")
                }
                .disabled(locked)
            }
            if let total = library.snapshotSizes[machine.id].map({ $0.values.reduce(0, +) }), total > 0 {
                Text("Together they take up to \(DiskSpace.capacity(total)). On this Mac’s file system a snapshot shares what the disk has not changed since, so they take less.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            HStack {
                TextField("Name", text: $name, prompt: Text("Name (optional)"))
                    .labelsHidden()
                    .textFieldStyle(.roundedBorder)
                    .frame(maxWidth: 220)
                    .onSubmit(take)
                Spacer()
                Button("Take Snapshot", action: take)
            }
            .disabled(locked)
        }
        .task { await library.loadSnapshots(machine) }
        .onAppear {
            switch library.asked {
            case .restore(let name): restoring = name
            case .delete(let name): deleting = name
            default: break
            }
        }
        .confirmationDialog(
            "Go back to “\(Self.title(of: restoring ?? ""))”?",
            isPresented: Binding(get: { restoring != nil }, set: { if !$0 { restoring = nil } })
        ) { [restoring] in
            Button("Restore") {
                guard let restoring else { return }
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

    /// The snapshot `notvm snapshot restore` takes by itself is named in words, here and in the questions about it.
    nonisolated static func title(of snapshot: String) -> String {
        if snapshot == "before-restore" { return String(localized: "Before a restore") }
        if snapshot.hasPrefix("before-restore-"), let number = Int(snapshot.dropFirst("before-restore-".count)) {
            return String(localized: "Before a restore · \(String(number))")
        }
        return AutoSnapshots.title(of: snapshot) ?? snapshot
    }

    /// Spaces become dashes; without a name, the time is one.
    private func take() {
        guard !locked else { return }
        let wanted = name.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: " ", with: "-")
        name = ""
        Task {
            if wanted.isEmpty {
                await library.takeSnapshot(of: machine)
            } else {
                await library.snapshot("save", wanted, of: machine)
            }
        }
    }
}
