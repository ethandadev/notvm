import SwiftUI

/// The machines taken off the list since the app opened, whose disks Undo may bring back.
@MainActor enum TakenOff {
    static var machines: [Machine] = []
}

extension Library {
    /// What the app knows of who has which file.
    var storageClaims: StorageSurvey.Claims {
        StorageSurvey.Claims(
            folder: folder, machines: machines,
            removed: TakenOff.machines + [lastRemoved?.machine].compactMap { $0 },
            busy: !working.isEmpty || !activity.isEmpty || !coming.isEmpty || !making.isEmpty)
    }

    /// Put a file nobody has in the Trash, with what is beside it. It is asked again first, as much may have changed
    /// since the page was drawn. Says whether it went.
    @discardableResult
    func trashSpare(_ item: StorageSurvey.Item, now: Date = .now) -> Bool {
        let fresh = StorageSurvey.take(storageClaims, now: now).items.first { $0.path == item.path }
        guard let fresh, fresh.kept == nil else {
            problem = String(localized: "“\(item.name)” was not moved to the Trash, as it may be in use now.")
            return false
        }
        do {
            try moveToTrash(URL(fileURLWithPath: fresh.path))
        } catch {
            problem = String(localized: "Could not move “\(fresh.name)” to the Trash: \(error.localizedDescription)")
            return false
        }
        if fresh.kind == .disk {
            for suffix in StorageSurvey.beside where Self.exists(URL(fileURLWithPath: fresh.path + suffix)) {
                try? moveToTrash(URL(fileURLWithPath: fresh.path + suffix))
            }
        }
        return true
    }
}

/// One page for all the room notvm takes: each machine's disks and snapshots, the disks no machine lists, the
/// installers, and what an import that did not finish left.
struct StoragePage: View {
    @Environment(Library.self) private var library
    /// The time files are looked at by; a picture of the page is taken later than its files were made.
    var now: @MainActor () -> Date = { .now }
    @Environment(\.openWindow) private var openWindow
    @State private var survey: StorageSurvey?
    @State private var asking: StorageSurvey.Item?
    @State private var looks = 0

    /// What, on changing, has the files looked at again.
    private struct Key: Equatable {
        var machines: [Machine]
        var activity: [UUID: String]
        var working: [String]
        var running: Set<UUID>
        var looks: Int
    }

    var body: some View {
        Form {
            if let survey {
                content(survey)
            } else {
                ProgressView("Looking at the files…")
            }
        }
        .formStyle(.grouped)
        .roundControls()
        .frame(minWidth: 460, minHeight: 360)
        .toolbar {
            Button("Check Again", systemImage: "arrow.clockwise") { looks += 1 }
        }
        .task(id: Key(
            machines: library.machines, activity: library.activity, working: library.working,
            running: library.running, looks: looks)
        ) {
            let claims = library.storageClaims
            let now = now()
            let found = await Task.detached { StorageSurvey.take(claims, now: now) }.value
            if !Task.isCancelled { survey = found }
        }
        .confirmationDialog(
            "Move “\(asking?.name ?? "")” to the Trash?",
            isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }), presenting: asking
        ) { item in
            Button("Move to Trash", role: .destructive) {
                library.trashSpare(item)
                looks += 1
            }
        } message: { item in
            switch item.kind {
            case .disk: Text("No machine uses this disk. Its snapshots and saved state go with it. The room is free once the Trash is emptied.")
            case .installer: Text("No machine uses this file. An installer can be downloaded again, but a copy made to try an image may hold what was written to it. The room is free once the Trash is emptied.")
            case .leftover: Text("This is what an import or transfer that did not finish left behind. The room is free once the Trash is emptied.")
            }
        }
    }

    @ViewBuilder private func content(_ survey: StorageSurvey) -> some View {
        Section {
            LabeledContent("notvm on this Mac") {
                Text("up to \(DiskSpace.format(survey.total))").monospacedDigit().fontWeight(.semibold)
            }
            if let free = library.diskVolume.free {
                LabeledContent("Free") { Text(DiskSpace.format(free)).monospacedDigit() }
            }
        } footer: {
            Text("Copies and snapshots share what has not changed between them, so deleting one may free less than its size.")
        }
        if !survey.machines.isEmpty {
            Section("Machines") {
                ForEach(survey.machines) { use in
                    LabeledContent {
                        Text(DiskSpace.format(use.total)).monospacedDigit()
                        Button("Show") {
                            library.page = .machine(use.id)
                            openWindow(id: "main")
                        }
                        .accessibilityLabel("Show \(use.name)")
                    } label: {
                        Text(use.name)
                        if use.snapshots > 0 {
                            Text("Disks \(DiskSpace.format(use.disks)), snapshots up to \(DiskSpace.format(use.snapshots))")
                        }
                    }
                }
            }
        }
        items("Disks without a machine", survey.items.filter { $0.kind == .disk })
        items("Installers", survey.items.filter { $0.kind == .installer })
        items("Unfinished imports and transfers", survey.items.filter { $0.kind == .leftover })
        if let doubt = survey.doubt {
            Section {
                Text("No disk or throwaway copy can be moved to the Trash from here: notvm cannot tell what uses them while “\(doubt)” cannot be read or is set aside.")
                    .textSelection(.enabled)
            }
        }
    }

    @ViewBuilder private func items(_ title: LocalizedStringKey, _ items: [StorageSurvey.Item]) -> some View {
        if !items.isEmpty {
            Section(title) {
                ForEach(items) { item in
                    LabeledContent {
                        Text(DiskSpace.format(item.bytes)).monospacedDigit()
                        if item.kept == nil {
                            Button("Trash…") { asking = item }
                                .accessibilityLabel("Move \(item.name) to the Trash")
                        }
                        Button("Show in Finder", systemImage: "folder") {
                            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: item.path)])
                        }
                        .labelStyle(.iconOnly)
                        .buttonBorderShape(.circle)
                        .help("Show in Finder")
                    } label: {
                        Text(item.name).lineLimit(1).truncationMode(.middle).help(item.path)
                        if let kept = item.kept { Text(why(kept)) }
                    }
                }
            }
        }
    }

    private func why(_ kept: StorageSurvey.Kept) -> String {
        switch kept {
        case .used(let name): String(localized: "Used by “\(name)”")
        case .removed(let name): String(localized: "“\(name)” can still be put back")
        case .lastRun: String(localized: "A machine was last started with it")
        case .under: String(localized: "Another disk is built on top of it")
        case .inUse: String(localized: "Open now")
        case .recent: String(localized: "Changed in the last few minutes")
        case .busy: String(localized: "Wait until notvm has finished copying")
        case .unsure: String(localized: "Cannot tell whether it is in use")
        case .linked: String(localized: "A link, or a file that is also somewhere else")
        }
    }
}
