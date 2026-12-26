import SwiftUI

/// Whether a download fits on the Mac, said before it is begun.
enum DownloadRoom {
    /// Left free beyond what the download needs, so that the machine made from it can begin.
    static let spare: Int64 = 2_000_000_000

    /// How much more room has to be made before an image of `bytes` can be fetched, or nil when it may be: a kept one
    /// needs none, and an unknown size or free space holds nothing up. macOS takes as much again once installed.
    static func shortfall(bytes: Int64?, kept: Bool, macos: Bool, free: Int64?) -> Int64? {
        guard !kept, let bytes, let free else { return nil }
        // The size is whatever the server said, which need not be one that can be added to.
        let needed = [bytes, macos ? bytes : 0, spare].reduce(0, Downloads.adding)
        return free < needed ? needed - free : nil
    }

    /// The line said beside an offer.
    static func words(free: Int64, shortfall: Int64?) -> String {
        let has = free.formatted(.byteCount(style: .file))
        guard let shortfall else { return String(localized: "\(has) free on this Mac") }
        let gigabytes = Int(max(1, (Double(shortfall) / 1_000_000_000).rounded(.up)))
        return String(localized: "\(has) free on this Mac. Not enough room. Free up about \(gigabytes) GB.")
    }
}

/// The free room beside an offered download, in orange when there is not enough of it. Nothing for a kept one, which
/// takes no more room.
struct RoomNote: View {
    @Environment(Library.self) private var library
    let installer: Installer
    let offer: Downloads.Offer

    var body: some View {
        if !offer.kept, let free = library.downloads.macFree {
            let shortfall = library.downloads.shortfall(of: offer, for: installer)
            Group {
                if shortfall != nil {
                    WarningLabel(text: DownloadRoom.words(free: free, shortfall: shortfall))
                } else {
                    Text(DownloadRoom.words(free: free, shortfall: nil)).foregroundStyle(.secondary)
                }
            }
            .font(.caption)
        }
    }
}

/// Whether what a snapshot, a copy or an export writes fits where it goes.
enum CopyRoom {
    /// Left free beyond it.
    static let spare: Int64 = 100_000_000

    /// What is kept beside a disk that goes into a snapshot or a copy of it.
    static let beside = ["", ".nvram", ".tpm", ".identity", ".setup"] + Library.macFiles

    /// The room `files` take: their whole length where a copy is written out, and only what they hold where empty
    /// parts are left out. A file that is not there takes none.
    static func bytes(_ files: [String], held: Bool) -> Int64 {
        files.reduce(0) { sum, file in
            var found = stat()
            guard stat(file, &found) == 0 else { return sum }
            return Downloads.adding(sum, held ? Int64(found.st_blocks) * 512 : Int64(found.st_size))
        }
    }

    /// The device `path` is on, links followed, or the one it will be on once it is made.
    static func device(_ path: String) -> dev_t? {
        var there = URL(fileURLWithPath: path).resolvingSymlinksInPath()
        while there.pathComponents.count > 1, !FileManager.default.fileExists(atPath: there.path) {
            there.deleteLastPathComponent()
        }
        var found = stat()
        return stat(there.path, &found) == 0 ? found.st_dev : nil
    }

    /// Why `needed` bytes do not fit on `volume`, or nil where they do or that cannot be told.
    static func refusal(needed: Int64, on volume: DiskVolume) -> String? {
        guard let free = volume.free, free < Downloads.adding(needed, spare) else { return nil }
        let needs = needed.formatted(.byteCount(style: .file))
        let has = max(0, free).formatted(.byteCount(style: .file))
        return String(localized: "Not enough room on “\(volume.name)”: this needs \(needs) and \(has) is free.")
    }
}

extension Library {
    /// Why the disks cannot be copied into `folder`, or nil where they can. On APFS a copy shares its room with what it
    /// is a copy of, so nothing is asked for what is on that volume already. From another one it is written out whole.
    func whyNoRoomToCopy(_ disks: [String], into folder: URL,
                         device: (String) -> dev_t? = CopyRoom.device) -> String? {
        let volume = self.volume(of: folder)
        let target = device(folder.path)
        let files = disks.flatMap { disk in CopyRoom.beside.map { disk + $0 } }
            .filter { !volume.sparse || device($0) != target }
        let needed = CopyRoom.bytes(files, held: false)
        return needed == 0 ? nil : CopyRoom.refusal(needed: needed, on: volume)
    }
}
