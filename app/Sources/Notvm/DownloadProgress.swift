import Foundation

/// How far a transfer has got, and about how long the rest will take.
struct DownloadProgress: Equatable {
    var done: Int64 = 0
    /// How large the whole is, if the server says.
    var total: Int64?
    /// Nil until enough has been seen to say, and always without a total.
    var secondsLeft: Double?

    var fraction: Double? {
        total.flatMap { $0 > 0 ? min(1, max(0, Double(done) / Double($0))) : nil }
    }

    /// "1.2 of 4 GB, about 6 minutes left", or as much of that as is known.
    var words: String {
        let formatter = ByteCountFormatter()
        formatter.countStyle = .file
        formatter.allowsNonnumericFormatting = false
        guard let total, total > 0 else { return formatter.string(fromByteCount: done) }
        // Both numbers in the unit of the whole, which is then said once.
        formatter.allowedUnits = total >= 1_000_000_000 ? .useGB : total >= 1_000_000 ? .useMB : .useKB
        formatter.includesUnit = false
        let part = formatter.string(fromByteCount: done)
        formatter.includesUnit = true
        let whole = String(localized: "\(part) of \(formatter.string(fromByteCount: total))")
        guard let secondsLeft else { return whole }
        return String(localized: "\(whole), \(Self.left(secondsLeft))")
    }

    /// The time still to go, to the nearest whole minute.
    static func left(_ seconds: Double) -> String {
        if seconds < 60 { return String(localized: "less than a minute left") }
        let minutes = Int((seconds / 60).rounded())
        if minutes == 1 { return String(localized: "about 1 minute left") }
        if minutes < 120 { return String(localized: "about \(minutes) minutes left") }
        return String(localized: "about \(Int((Double(minutes) / 60).rounded())) hours left")
    }
}

/// The speed of a transfer, smoothed so that the time left does not jump about. Its clock is not the Mac's, which may
/// be set back meanwhile.
struct TransferRate {
    /// Nothing is said of the time left before this much of the transfer has been watched.
    static let watchFor: Duration = .seconds(5)
    /// Samples closer together than this say more about the network's bursts than its speed.
    private static let apart: TimeInterval = 0.5

    private var start: (at: ContinuousClock.Instant, done: Int64)?
    private var last: (at: ContinuousClock.Instant, done: Int64)?
    private var bytesPerSecond: Double?

    mutating func secondsLeft(done: Int64, total: Int64?, at now: ContinuousClock.Instant) -> Double? {
        guard let start, let last else {
            start = (now, done)
            last = (now, done)
            return nil
        }
        let step = (now - last.at) / .seconds(1)
        if step >= Self.apart {
            let speed = Double(done - last.done) / step
            let overall = Double(done - start.done) / ((now - start.at) / .seconds(1))
            // The longer since the last look, the more the new figure counts: a quarter of an hour ago is no guide.
            let weight = 1 - exp(-step / 8)
            bytesPerSecond = bytesPerSecond.map { $0 + (speed - $0) * weight } ?? overall
            self.last = (now, done)
        }
        guard let total, now - start.at >= Self.watchFor, let bytesPerSecond, bytesPerSecond > 0
        else { return nil }
        return Double(max(0, total - done)) / bytesPerSecond
    }
}
