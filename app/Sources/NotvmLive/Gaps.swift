import CoreGraphics

/// Spaces that the reading of a picture swallowed. After a slash it often does, and `/trixie/ for help` becomes a link
/// to `/trixie/for`, which is another page. The gap is there in the picture, so it is looked for there.
enum Gaps {
    /// The part of `box` (in parts of `picture`, from its top left) that a link is in, and how many of its characters
    /// are its own. The box is that of the whole `word`, whose link begins after `before` characters.
    static func trim(_ word: Substring, linkAfter before: Int, box: CGRect, of picture: CGImage) -> (box: CGRect, characters: Int) {
        let characters = Array(word)
        var (left, right, end) = (CGFloat(0), CGFloat(1), characters.count)
        if let ink = columns(box, of: picture), characters.count > 4 {
            // What a space is swallowed after is nearly always a sign and no letter.
            let ends = (before + 1..<characters.count).filter { !characters[$0 - 1].isLetter && !characters[$0 - 1].isNumber }
            for gap in gaps(in: ink, height: box.height * CGFloat(picture.height)) {
                // Letters are not all as wide, so the character counted to is only near it.
                let guess = Int((CGFloat(gap.lowerBound) / CGFloat(ink.count) * CGFloat(characters.count)).rounded())
                if before > 0, abs(guess - before) <= 4 {
                    left = CGFloat(gap.upperBound) / CGFloat(ink.count)
                } else if let near = ends.min(by: { abs($0 - guess) < abs($1 - guess) }), abs(near - guess) <= 4 {
                    (right, end) = (CGFloat(gap.lowerBound) / CGFloat(ink.count), near)
                    break
                }
            }
        }
        return (CGRect(x: box.minX + left * box.width, y: box.minY, width: (right - left) * box.width, height: box.height),
                end - before)
    }

    /// The runs of empty columns that are much wider than those between letters, for text `height` high.
    static func gaps(in ink: [Bool], height: CGFloat) -> [Range<Int>] {
        var found: [Range<Int>] = []
        var start: Int?
        for (column, inked) in ink.enumerated() {
            if inked {
                // What is empty before the first letter is no gap.
                if let start, start > 0 { found.append(start..<column) }
                start = nil
            } else if start == nil {
                start = column
            }
        }
        // The widths fall into those between letters and those between words, with a jump from one to the other.
        let widths = found.map(\.count).sorted(by: >)
        for (wider, next) in zip(widths, widths.dropFirst()) where CGFloat(wider) >= height * 0.16 && CGFloat(wider) >= CGFloat(next) * 1.6 {
            return found.filter { $0.count >= wider }
        }
        return []
    }

    /// Whether each column of the box has anything but the background in it.
    private static func columns(_ box: CGRect, of picture: CGImage) -> [Bool]? {
        let place = CGRect(x: box.minX * CGFloat(picture.width), y: box.minY * CGFloat(picture.height),
                           width: box.width * CGFloat(picture.width), height: box.height * CGFloat(picture.height)).integral
        guard let part = picture.cropping(to: place), part.width > 8, part.height > 4 else { return nil }
        let (width, height) = (part.width, part.height)
        var gray = [UInt8](repeating: 0, count: width * height)
        let drawn = gray.withUnsafeMutableBytes { bytes -> Bool in
            guard let context = CGContext(data: bytes.baseAddress, width: width, height: height, bitsPerComponent: 8,
                                          bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
                                          bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return false }
            context.draw(part, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        guard drawn else { return nil }
        var counts = [Int](repeating: 0, count: 256)
        for value in gray { counts[Int(value)] += 1 }
        let back = counts.indices.max { counts[$0] < counts[$1] } ?? 0
        var ink = [Bool](repeating: false, count: width)
        for row in 0..<height {
            let inked = (0..<width).filter { abs(Int(gray[row * width + $0]) - back) > 48 }
            // A line under the text is no part of it.
            if inked.count * 10 < width * 8 { for column in inked { ink[column] = true } }
        }
        return ink
    }
}
