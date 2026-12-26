import Foundation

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
