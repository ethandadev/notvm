import Darwin
import Foundation

/// The socket every running machine listens on (see `crates/notvm-cli/src/control.rs`). With it the app sees and
/// stops machines it did not start itself: one left running when the app quit, or one started in a terminal.
enum Control {
    /// FNV-1a of the disk's real path, as notvm names the socket.
    static func socketName(_ path: String) -> String {
        let hash = path.utf8.reduce(UInt64(0xcbf2_9ce4_8422_2325)) { ($0 ^ UInt64($1)) &* 0x100_0000_01b3 }
        return String(repeating: "0", count: max(0, 16 - String(hash, radix: 16).count)) + String(hash, radix: 16) + ".sock"
    }

    /// What a running machine says of itself.
    struct Status: Equatable, Sendable {
        var pid: Int32
        var paused: Bool
        /// Whether its sound is off. Nil for a notvm that cannot turn it off.
        var muted: Bool?
        /// How loud it is on the Mac, in percent. Nil for a notvm that cannot set it.
        var volume: Int?
        /// Whether the guest is being told its adapter is out. Nil for a machine with no battery to say it of.
        var unplugged: Bool?

        /// From the answer to `status`: `running <process> <disk>`, or `paused` in place of `running`.
        init?(_ answer: String) {
            let words = answer.split(separator: " ", maxSplits: 2)
            guard words.count == 3, words[0] == "running" || words[0] == "paused", let pid = Int32(words[1]),
                  // 0 and -1 are not a process but groups of them, and 1 is launchd: this is only ever one machine.
                  pid > 1 else {
                return nil
            }
            self.pid = pid
            paused = words[0] == "paused"
        }
    }

    /// Whether `path` is where a program that runs machines is: notvm, or notvm-mac for a Mac.
    static func isMachineProgram(_ path: String) -> Bool {
        ["notvm", "notvm-mac"].contains((path as NSString).lastPathComponent)
    }

    /// Whether `pid` is, at this moment, a process that runs machines. A number that a socket gave long ago may have
    /// gone to something else since, which must not be killed in a machine's place.
    static func isMachine(_ pid: Int32) -> Bool {
        guard pid > 1 else { return false }
        var path = [CChar](repeating: 0, count: 4096)
        guard proc_pidpath(pid, &path, UInt32(path.count)) > 0 else { return false }
        return isMachineProgram(String(cString: path))
    }

    /// When the run that `pid` belongs to began. A machine that is reset runs on in a new process under the same
    /// supervisor, so it is the outermost of the machine's processes that tells. Nil when `pid` is gone.
    static func runStarted(_ pid: Int32) -> Date? {
        func info(of pid: Int32) -> proc_bsdinfo? {
            var info = proc_bsdinfo()
            let size = Int32(MemoryLayout<proc_bsdinfo>.size)
            return proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size ? info : nil
        }
        guard var found = info(of: pid) else { return nil }
        while isMachine(Int32(found.pbi_ppid)), let parent = info(of: Int32(found.pbi_ppid)) { found = parent }
        return Date(timeIntervalSince1970: Double(found.pbi_start_tvsec) + Double(found.pbi_start_tvusec) / 1_000_000)
    }

    static func status(_ disk: String, within milliseconds: Int32 = 200) -> Status? {
        guard var status = ask(disk, "status", within: milliseconds).flatMap(Status.init) else { return nil }
        status.muted = ask(disk, "mute", within: milliseconds).flatMap(muted(in:))
        // Only where there is sound to set. An earlier notvm answers "unknown request".
        if status.muted != nil { status.volume = ask(disk, "volume", within: milliseconds).flatMap(volume(in:)) }
        status.unplugged = ask(disk, "unplugged", within: milliseconds).flatMap(unplugged(in:))
        return status
    }

    /// From the answer to `mute`: `muted yes` or `muted no`. Nil for any other, as from an earlier notvm or a machine
    /// with no sound card.
    static func muted(in answer: String) -> Bool? {
        answer == "muted yes" ? true : answer == "muted no" ? false : nil
    }

    /// From the answer to `volume`: `volume <0-100>`. Nil for any other, as for `muted(in:)`.
    static func volume(in answer: String) -> Int? {
        guard answer.hasPrefix("volume "), let percent = Int(answer.dropFirst(7)), (0...100).contains(percent) else { return nil }
        return percent
    }

    /// From the answer to `unplugged`: `unplugged yes` or `unplugged no`, and nil for any other, as with `muted(in:)`.
    static func unplugged(in answer: String) -> Bool? {
        answer == "unplugged yes" ? true : answer == "unplugged no" ? false : nil
    }

    /// The Mac's memory the machine takes, in bytes, from the answer to `memory`: `memory <bytes> twice=<bytes>`, the
    /// second being what macOS counts beyond that. Nil for any other answer, as from an earlier notvm.
    static func memory(in answer: String) -> UInt64? {
        let words = answer.split(separator: " ")
        guard words.count >= 2, words[0] == "memory", let bytes = UInt64(words[1]), bytes <= Int64.max else { return nil }
        return bytes
    }

    /// Where the sockets may be, in the order notvm looks (`directory` in `crates/notvm-cli/src/control.rs`): /tmp, whose
    /// folder anyone could have made before us, and then the folder of this user's caches that nobody else can enter.
    static func socketFolders(user: uid_t = getuid(), caches: String? = userCacheFolder()) -> [String] {
        ["/tmp/notvm-\(user)"] + (caches.map { [($0 as NSString).appendingPathComponent("notvm")] } ?? [])
    }

    /// The system's folder for this user's caches, as `confstr` gives it.
    static func userCacheFolder() -> String? {
        var found = [CChar](repeating: 0, count: 1024)
        let length = confstr(_CS_DARWIN_USER_CACHE_DIR, &found, found.count)
        guard length > 1, length <= found.count else { return nil }
        return String(cString: found)
    }

    /// Whether the folder is ours and ours alone, as notvm makes it. Anyone may make folders in /tmp, and what is
    /// sent to a machine can be private: the clipboard is typed into it through here.
    static func isPrivate(_ folder: String) -> Bool {
        var found = stat()
        return lstat(folder, &found) == 0 && found.st_mode & S_IFMT == S_IFDIR && found.st_uid == getuid()
            && found.st_mode & 0o077 == 0
    }

    /// The forwards in a machine's answer to `ports` ("ports 2222:22 8080:80"), as (port of this Mac, port of the
    /// machine). Nil for any other answer.
    static func ports(in answer: String) -> [(host: Int, guest: Int)]? {
        guard answer == "ports" || answer.hasPrefix("ports ") else { return nil }
        var found: [(host: Int, guest: Int)] = []
        for pair in answer.dropFirst(5).split(separator: " ") {
            let numbers = pair.split(separator: ":", omittingEmptySubsequences: false).map { Int($0) }
            guard numbers.count == 2, let host = numbers[0], let guest = numbers[1],
                  (1...65535).contains(host), (1...65535).contains(guest) else { return nil }
            found.append((host, guest))
        }
        return found
    }

    /// Whether `text` can stand in a request, which a line break would end. Looked for byte by byte: a carriage return
    /// and a line feed together are one character to Swift, and equal to neither of them.
    static func isOneLine(_ text: String) -> Bool { !text.utf8.contains { $0 == 10 || $0 == 13 } }

    /// Send one request to the machine running `disk`. Nil when none is.
    static func ask(_ disk: String, _ request: String, within milliseconds: Int32 = 200) -> String? {
        guard let real = realpath(disk, nil) else { return nil }
        defer { free(real) }
        guard let folder = socketFolders().first(where: isPrivate) else { return nil }
        let path = folder + "/" + socketName(String(cString: real))

        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else { return nil }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }

        let descriptor = socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else { return nil }
        defer { close(descriptor) }
        // A machine that has hung must not take the app with it. One that has gone must not kill the app by signal.
        var wait = timeval(tv_sec: Int(milliseconds / 1000), tv_usec: (milliseconds % 1000) * 1000)
        setsockopt(descriptor, SOL_SOCKET, SO_RCVTIMEO, &wait, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(descriptor, SOL_SOCKET, SO_SNDTIMEO, &wait, socklen_t(MemoryLayout<timeval>.size))
        var on: Int32 = 1
        setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        let connected = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                connect(descriptor, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard connected == 0 else { return nil }

        let line = Array((request + "\n").utf8)
        guard write(descriptor, line, line.count) == line.count else { return nil }
        var answer = [UInt8](repeating: 0, count: 2048)
        let length = read(descriptor, &answer, answer.count)
        guard length > 0 else { return nil }
        return String(decoding: answer[..<length], as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
