import AppKit

/// What the menus and the sidebar do to a machine that the page of a machine does with a button of its own.
extension Library {
    /// Give a machine another name. A blank one, or the same one, changes nothing; says whether it was changed.
    @discardableResult
    func rename(_ id: UUID, to name: String) -> Bool {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, var machine = machines.first(where: { $0.id == id }), machine.name != name else { return false }
        machine.name = name
        update(machine)
        // Allowed, but the two are then told apart only by their pictures, and links go by name.
        if MachineNaming.isTaken(name, in: machines.filter { $0.id != id }.map(\.name)) {
            Notices.shared.post(String(localized: "Another machine is also called “\(name)”."),
                                symbol: "exclamationmark.triangle", lasting: Notices.withAction)
        }
        return true
    }

    /// Ask where to save a machine as one file, and save it there, after saying what the file cannot hold. Afterwards
    /// the window says so, with a way to see it.
    func exportWithPanel(_ machine: Machine) {
        guard !running.contains(machine.id), !busy.contains(machine.id) else { return }
        let warnings = exportWarnings(for: machine)
        if !warnings.isEmpty, Self.exportAlert(warnings).runModal() != .alertFirstButtonReturn { return }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "\(machine.name).notvm"
        panel.allowedContentTypes = [.init(filenameExtension: "notvm") ?? .data]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task { await exportAnnounced(machine, to: url) }
    }

    /// Export a machine, and say so only when the file is there.
    func exportAnnounced(_ machine: Machine, to url: URL) async {
        guard await export(machine, to: url) else { return }
        Notices.shared.post(String(localized: "Exported “\(machine.name)”"), action: .init(
            title: String(localized: "Show")
        ) { NSWorkspace.shared.activateFileViewerSelecting([url]) })
    }

    /// The question before an export that leaves something behind.
    static func exportAlert(_ warnings: [String]) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = String(localized: "Not everything can be exported")
        alert.informativeText = warnings.joined(separator: "\n\n")
        alert.addButton(withTitle: String(localized: "Export Anyway"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        return alert
    }

    /// Take a snapshot, named `name` or by the date, and say so when there is one more. `fromMenuBar` says it was asked
    /// for where the window's notices may not be seen.
    func takeSnapshotAnnounced(of machine: Machine, named name: String? = nil, fromMenuBar: Bool = false) async {
        if snapshots[machine.id] == nil { await loadSnapshots(machine) }
        let before = snapshots[machine.id]?.count ?? 0
        if let why = whyNoRoomToCopy([machine.disk], into: URL(fileURLWithPath: machine.disk).deletingLastPathComponent()) {
            problem = why
            return
        }
        if let name { await snapshot("save", name, of: machine) } else { await takeSnapshot(of: machine) }
        guard (snapshots[machine.id]?.count ?? 0) > before else { return }
        let id = machine.id
        let said = String(localized: "Snapshot taken of “\(machine.name)”")
        if fromMenuBar, notifyIfUnseen(machine.name, said, id: "\(id.uuidString).snapshot") { return }
        Notices.shared.post(said, action: .init(
            title: String(localized: "Show")
        ) { [weak self] in
            MachineTab.show(.snapshots, for: id)
            self?.page = .machine(id)
        })
    }

    /// Say `text` under `title` in a notification, when notifications are wanted and the main window, where the notice
    /// would be, is not on the screen. False leaves it to the notice.
    func notifyIfUnseen(_ title: String, _ text: String, id: String) -> Bool {
        guard UserDefaults.standard.object(forKey: Settings.notify) as? Bool ?? true, !mainWindowShown() else {
            return false
        }
        notify(title, text, id)
        return true
    }

    /// Duplicate a machine, go to the copy, and say what it is called.
    @discardableResult
    func duplicateAnnounced(_ machine: Machine) async -> UUID? {
        // A second disk from elsewhere is not copied, and takes no room.
        let copied = [machine.disk] + [machine.secondDisk].compactMap { $0 }.filter(isInDisks)
        if let why = whyNoRoomToCopy(copied, into: disks) {
            problem = why
            return nil
        }
        guard let id = await duplicate(machine) else { return nil }
        page = .machine(id)
        if let copy = machines.first(where: { $0.id == id }) {
            if let second = machine.secondDisk, copy.secondDisk == nil {
                // Longer to read than a plain notice, so it stays as long as one with a button.
                let text = FileManager.default.fileExists(atPath: second)
                    ? String(localized: "Made “\(copy.name)” without its second disk, which is outside notvm’s library")
                    : String(localized: "Made “\(copy.name)” without its second disk, which is missing")
                Notices.shared.post(text, symbol: "exclamationmark.triangle", lasting: Notices.withAction)
            } else {
                Notices.shared.post(String(localized: "Made “\(copy.name)”"), symbol: "doc.on.doc")
            }
        }
        return id
    }
}
