import Foundation

/// The size of a machine's disk, as the guest sees it.
///
/// The engine shows the larger of the raw file and the profile's `disk_bytes`, which is 500,107,862,016 where the
/// profile says nothing. A machine made with a size recorded is told that size, so the guest sees what was picked, and
/// more once the file is made bigger. One without (made before 1.0.0, or with a disk that was added as it is) is told
/// nothing, for good: a disk that shrinks under a system destroys what is on it.
extension Machine {
    /// The drive of notvm's own name that holds about so much, if Samsung made one: within a tenth, which is what
    /// `scripts/scorecard.sh` looks for. For any other size the drive keeps its usual name.
    nonisolated static func driveModel(for bytes: UInt64) -> String? {
        [("250GB", 250e9), ("500GB", 500e9), ("1TB", 1e12), ("2TB", 2e12)]
            .first { abs(Double(bytes) / $0.1 - 1) < 0.1 }
            .map { "Samsung SSD 970 EVO Plus \($0.0)" }
    }

    /// The hardware profile `notvm --profile` reads for this machine, or nil when it has nothing to say.
    var hardwareProfile: String? {
        let names = identity?.profile(seed: id)
        guard let diskBytes else { return names }
        var lines = names ?? ""
        // A name typed by hand counts over the one that fits.
        if Identity.clean(identity?.disk) == nil, let model = Self.driveModel(for: diskBytes) {
            lines += "disk_model = \"\(model)\"\n"
        }
        return lines + "disk_bytes = \(diskBytes)\n"
    }
}
