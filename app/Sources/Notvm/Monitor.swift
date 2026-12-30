import Darwin
import Foundation

/// What a running machine's process is using, as the Mac counts it.
struct Usage: Equatable {
    /// Processor time as a share of one core: 2.5 is two and a half cores busy.
    var cores: Double
    /// The memory the machine holds on the Mac, in bytes. Activity Monitor can show up to twice as much: macOS counts
    /// the pages that both the guest and notvm have used once for each.
    var memory: UInt64
}

/// Turns the running totals of processes into rates.
struct Meter {
    private var last: [Int32: (cpu: Double, at: ContinuousClock.Instant)] = [:]

    /// Nil when there is no such process. `taken` is the memory the machine says it takes; for one that does not
    /// say, the memory is what macOS counts.
    mutating func read(_ pid: Int32, taken: UInt64? = nil) -> Usage? {
        var info = rusage_info_v4()
        let status = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
        }
        guard status == 0 else {
            last[pid] = nil
            return nil
        }
        var timebase = mach_timebase_info_data_t()
        mach_timebase_info(&timebase)
        // The times are in the Mac's ticks, not nanoseconds.
        let nanoseconds = Double(info.ri_user_time + info.ri_system_time) * Double(timebase.numer) / Double(timebase.denom)
        let now = ContinuousClock.now
        let before = last[pid]
        last[pid] = (nanoseconds / 1e9, now)
        let cores = before.map { max(0, (nanoseconds / 1e9 - $0.cpu) / ((now - $0.at) / .seconds(1))) } ?? 0
        return Usage(cores: cores, memory: taken ?? info.ri_phys_footprint)
    }
}

/// How much of the Mac's disk a machine's disk takes, against how big the machine believes it is.
struct DiskSpace: Equatable {
    var used: Int64
    var size: Int64

    init?(_ path: String) {
        var info = stat()
        guard stat(path, &info) == 0 else { return nil }
        used = Int64(info.st_blocks) * 512
        size = Int64(info.st_size)
        // notvm's own formats hold the disk's size in their header; the file is only as long as what was written.
        let header: [String: UInt64] = ["ndisk": 16, "nenc": 32]
        if let at = header[URL(fileURLWithPath: path).pathExtension.lowercased()],
           let file = FileHandle(forReadingAtPath: path) {
            defer { try? file.close() }
            if (try? file.seek(toOffset: at)) != nil, let bytes = try? file.read(upToCount: 8), bytes.count == 8 {
                size = Int64(bitPattern: bytes.withUnsafeBytes { UInt64(littleEndian: $0.loadUnaligned(as: UInt64.self)) })
            }
        }
    }

    var label: String {
        "\(Self.format(used)) on this Mac of \(Self.capacity(size))"
    }

    /// Room taken on the Mac, counted as Finder counts it.
    static func format(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    /// A disk's size or an amount of memory, in the powers of two they are set in: 64 GB, not 68.72 GB.
    static func capacity(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .memory)
    }
}
