import AppKit

/// What the system hands the app to open: `notvm://` links, and files opened from the Finder or dropped on the Dock icon.
extension Library {
    @discardableResult
    func opened(_ url: URL) -> Task<Void, Never>? {
        guard url.isFileURL else { return MachineLink(url).map { follow($0) } }
        return Task {
            // The app may have been opened by this file, and does not yet know which disks are in use.
            await looked()
            switch url.pathExtension.lowercased() {
            case "notvm":
                // A double click is easily made by mistake, and an import copies a whole disk.
                guard confirmImport(url.deletingPathExtension().lastPathComponent) else { return }
                if let id = await importMachine(from: url) { page = .machine(id) }
            case "utm", "pvm":
                guard confirmImport(url.deletingPathExtension().lastPathComponent) else { return }
                if let id = await importBundle(url) { page = .machine(id) }
            case "iso", "ipsw":
                // One form holds one image: any more are kept as machines, as when they are dropped on the window.
                guard openedImage == nil else {
                    keep(installer: url)
                    return
                }
                openedImage = url
                if !welcoming { creating = true }
            default:
                accept([url])
            }
        }
    }

    /// The question before a machine is imported because its file was opened.
    static func importAlert(_ name: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = String(localized: "Import “\(name)”?")
        alert.informativeText = String(localized: "notvm copies the machine into its library. The file stays where it is.")
        alert.addButton(withTitle: String(localized: "Import"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        return alert
    }
}
