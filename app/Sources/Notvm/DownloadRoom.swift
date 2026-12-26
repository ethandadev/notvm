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
