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
            if library.isSuspended(machine) {
                Text("A snapshot of a suspended machine holds its disk only, as after cutting the power.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            ForEach(library.snapshots[machine.id] ?? [], id: \.self) { snapshot in
                LabeledContent(snapshot == "before-restore" ? "Before the last restore" : snapshot) {
                    Button("Restore…") { restoring = snapshot }
                    Button("Delete", systemImage: "trash", role: .destructive) { deleting = snapshot }
                        .labelStyle(.iconOnly)
                        .help("Delete this snapshot")
                }
                .disabled(locked)
            }
            HStack {
                TextField("Name", text: $name, prompt: Text("before-update"))
                    .labelsHidden()
                    .onSubmit(take)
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
            "Go back to “\(restoring ?? "")”?",
            isPresented: Binding(get: { restoring != nil }, set: { if !$0 { restoring = nil } })
        ) { [restoring] in
            Button("Restore") {
                guard let restoring else { return }
                Task { await library.snapshot("restore", restoring, of: machine) }
            }
        } message: {
            Text("What the disk holds now is kept as “Before the last restore”."
                 + (library.isSuspended(machine) ? " The suspended state is discarded." : ""))
        }
        .confirmationDialog(
            "Delete the snapshot “\(deleting ?? "")”?",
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
