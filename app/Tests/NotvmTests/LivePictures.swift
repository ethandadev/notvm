import AppKit

@testable import NotvmLive

/// Made pictures of what a machine may show, for the tests of Live Screen. Drawn in memory; nothing is shown.
@MainActor
enum LivePictures {
    nonisolated static let names = ["terminal", "installer", "browser"]
    /// One of the pictures macOS offers for an account.
    static var photo: NSImage? {
        let folder = "/Library/User Pictures/Animals"
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder)) ?? []
        return names.first { $0.hasPrefix("Parrot") }.flatMap { NSImage(contentsOfFile: "\(folder)/\($0)") }
    }

    /// The picture as the machine's process hands it over: words of 0x00RRGGBB.
    static func words(_ size: (Int, Int), _ draw: (CGFloat) -> Void) -> [UInt32] {
        var words = [UInt32](repeating: 0, count: size.0 * size.1)
        words.withUnsafeMutableBytes { bytes in
            let layout = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.noneSkipFirst.rawValue
            let context = CGContext(data: bytes.baseAddress, width: size.0, height: size.1, bitsPerComponent: 8,
                                    bytesPerRow: size.0 * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: layout)!
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
            draw(CGFloat(size.1))
            NSGraphicsContext.restoreGraphicsState()
        }
        return words
    }

    static func make(_ name: String, dark: Bool = false) -> CGImage {
        let size = name == "browser" ? (1920, 1080) : (1280, 800)
        let words = words(size) { height in
            let back = dark ? NSColor(white: 0.12, alpha: 1) : .white
            let ink = dark ? NSColor(white: 0.92, alpha: 1) : NSColor(white: 0.1, alpha: 1)
            back.setFill()
            NSRect(x: 0, y: 0, width: size.0, height: size.1).fill()
            func text(_ line: String, _ x: CGFloat, _ top: CGFloat, _ size: CGFloat = 20, mono: Bool = false) {
                let font = mono ? NSFont.monospacedSystemFont(ofSize: size, weight: .regular) : .systemFont(ofSize: size)
                let line = NSAttributedString(string: line, attributes: [.font: font, .foregroundColor: ink])
                line.draw(at: NSPoint(x: x, y: height - top - line.size().height))
            }
            switch name {
            case "terminal":
                let lines = ["lab@debian:~$ sudo apt update", "Hit:1 https://deb.debian.org/debian trixie InRelease",
                             "E: Unable to locate package neofetch", "lab@debian:~$ sh install.sh",
                             "    inet 192.168.64.12/24 brd 192.168.64.255 scope global"]
                for (index, line) in lines.enumerated() { text(line, 20, 20 + CGFloat(index) * 26, 17, mono: true) }
            case "installer":
                text("Install Debian 13", 80, 60, 34)
                text("The installation failed. Error 0x80070057", 80, 150)
                text("See https://www.debian.org/releases/trixie/ for help,", 80, 190)
                text("Wählen Sie eine Sprache für die Installation aus.", 80, 290)
            case "browser":
                text("Contact the Museum", 200, 140, 40)
                text("Call us at (415) 555-0132 between 9 and 5.", 200, 220)
                text("Write to hello@example.com or visit www.example.org/tickets", 200, 260)
                text("Le musée est ouvert tous les jours sauf le lundi.", 200, 360)
            case "photo":
                photo?.draw(in: NSRect(x: 400, y: 100, width: 600, height: 600))
            default: break
            }
        }
        return words.withUnsafeBufferPointer { Picture.make($0.baseAddress!, size.0, size.1)! }
    }
}
