import SwiftUI

/// What a machine's disks and snapshots take of the Mac's room, against the size the machine sees.
struct DiskUsage: Equatable {
    struct Part: Equatable, Identifiable {
        let id: String
        let title: String
        /// The size the machine sees.
        let virtual: Int64
        /// What the file takes on this Mac. Less, for a disk that has not been filled.
        let actual: Int64
    }

    var parts: [Part]
    /// What the snapshots take, in all, and how many of the app's own are among them.
    var snapshotBytes: Int64
    var snapshotCount: Int
    var automatic: [String]

    var virtualTotal: Int64 { parts.reduce(0) { $0 + $1.virtual } }
    var actualTotal: Int64 { parts.reduce(snapshotBytes) { $0 + $1.actual } }

    /// Read the sizes of the files. `snapshotSizes` is what each snapshot takes, as the library has found it.
    static func measure(
        disk: String, secondDisk: String?, snapshots: [String], snapshotSizes: [String: Int64]
    ) -> DiskUsage {
        var parts: [Part] = []
        if let space = DiskSpace(disk) {
            parts.append(Part(id: "disk", title: String(localized: "Disk"), virtual: space.size, actual: space.used))
        }
        if let secondDisk, let space = DiskSpace(secondDisk) {
            parts.append(Part(id: "second", title: String(localized: "Second disk"), virtual: space.size, actual: space.used))
        }
        return DiskUsage(
            parts: parts, snapshotBytes: snapshots.reduce(0) { $0 + (snapshotSizes[$1] ?? 0) },
            snapshotCount: snapshots.count, automatic: snapshots.filter { AutoSnapshots.parse($0) != nil })
    }
}

/// The page's section on room: how much each disk has been given and how much of that it takes, and the snapshots.
struct DiskUsageSection: View {
    @Environment(Library.self) private var library
    let machine: Machine
    @State private var deleting = false

    private var locked: Bool { library.running.contains(machine.id) || library.busy.contains(machine.id) }

    var body: some View {
        let usage = DiskUsage.measure(
            disk: machine.disk, secondDisk: machine.secondDisk, snapshots: library.snapshots[machine.id] ?? [],
            snapshotSizes: library.snapshotSizes[machine.id] ?? [:])
        Section("Disk usage") {
            ForEach(usage.parts) { part in
                LabeledContent(part.title) {
                    Text("\(DiskSpace.format(part.actual)) of \(DiskSpace.capacity(part.virtual))")
                        .monospacedDigit()
                }
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isStaticText)
            }
            if usage.snapshotCount > 0 {
                LabeledContent("Snapshots (\(usage.snapshotCount))") {
                    Text("up to \(DiskSpace.format(usage.snapshotBytes))").monospacedDigit()
                }
            }
            LabeledContent("Together on this Mac") {
                Text("up to \(DiskSpace.format(usage.actualTotal))").monospacedDigit().fontWeight(.semibold)
            }
            if !usage.automatic.isEmpty {
                Button("Delete the app’s own snapshots (\(usage.automatic.count))…", role: .destructive) { deleting = true }
                    .disabled(locked)
                if library.running.contains(machine.id) {
                    Text("Shut down the machine to delete snapshots.").font(.caption).foregroundStyle(.secondary)
                }
            }
            Text("A disk takes room only for what has been written to it. A snapshot shares what the disk has not changed since, so the figures are the most each can take.")
                .font(.caption).foregroundStyle(.secondary)
        }
        .task { await library.loadSnapshots(machine) }
        .confirmationDialog("Delete the snapshots the app took by itself?", isPresented: $deleting) {
            Button("Delete", role: .destructive) { Task { await library.deleteAutomaticSnapshots(of: machine) } }
        } message: {
            Text("Those taken before a restore, before making a disk bigger, or on a schedule. Snapshots you took yourself stay. This cannot be undone.")
        }
    }
}
