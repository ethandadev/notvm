import CryptoKit
import Foundation

/// The files of a machine on their way, in pieces that each carry their own checksum.
enum TransferFiles {
    static let piece = 4 << 20

    /// What a file is when a piece of it is read: its hash, and its bytes unless they are all zeros.
    struct Piece: Sendable {
        let hash: Data
        let bytes: Data?
    }

    /// A file read piece by piece. Holes are found without reading them, so that an empty 500 GB takes no time.
    final class Source {
        private let descriptor: Int32
        let size: Int64
        private let piece: Int
        private var zeros: [Int: Data] = [:]

        init(_ file: URL, piece: Int) throws {
            descriptor = open(file.path, O_RDONLY | O_CLOEXEC)
            guard descriptor >= 0 else { throw TransferFiles.failure() }
            var found = stat()
            guard fstat(descriptor, &found) == 0 else {
                close(descriptor)
                throw TransferFiles.failure()
            }
            size = Int64(found.st_size)
            self.piece = piece
        }

        deinit { close(descriptor) }

        var count: Int { Int((size + Int64(piece) - 1) / Int64(piece)) }

        func read(_ index: Int) throws -> Piece {
            let offset = Int64(index) * Int64(piece)
            let length = Int(min(Int64(piece), size - offset))
            let next = lseek(descriptor, offset, SEEK_DATA)
            // No data at all after here is ENXIO.
            let hole = next >= offset + Int64(length) || (next < 0 && errno == ENXIO)
            if !hole {
                var data = Data(count: length)
                let got = data.withUnsafeMutableBytes { pread(descriptor, $0.baseAddress, length, offset) }
                guard got == length else { throw TransferFiles.failure() }
                if !TransferFiles.isZeros(data) {
                    return Piece(hash: Data(SHA256.hash(data: data)), bytes: data)
                }
            }
            let hash = zeros[length] ?? Data(SHA256.hash(data: Data(count: length)))
            zeros[length] = hash
            return Piece(hash: hash, bytes: nil)
        }

        /// The one hash of the whole file, made of the hashes of its pieces.
        func digest() throws -> Data {
            var all = SHA256()
            for index in 0..<count {
                all.update(data: try read(index).hash)
            }
            return Data(all.finalize())
        }
    }

    /// A file being written. Never through a link, and empty parts stay empty.
    final class Sink {
        private let descriptor: Int32

        init(_ file: URL) throws {
            descriptor = open(file.path, O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0o600)
            guard descriptor >= 0 else { throw TransferFiles.failure() }
            var found = stat()
            guard fstat(descriptor, &found) == 0, found.st_mode & S_IFMT == S_IFREG, found.st_nlink == 1 else {
                close(descriptor)
                throw TransferError.refused(String(localized: "What had arrived so far is not a plain file."))
            }
        }

        deinit { close(descriptor) }

        private var length: Int64 {
            var found = stat()
            return fstat(descriptor, &found) == 0 ? Int64(found.st_size) : 0
        }

        func truncate(to size: Int64) throws {
            guard ftruncate(descriptor, size) == 0 else { throw TransferFiles.failure() }
        }

        /// Put a piece of `length` bytes at `offset`; `bytes` is nil for one that is all zeros.
        func write(_ bytes: Data?, length: Int, at offset: Int64) throws {
            let end = offset + Int64(length)
            let old = self.length
            if offset >= old {
                // Into new room: only what is not zero takes any.
                try truncate(to: end)
                guard let bytes else { return }
                let block = 64 << 10
                for start in stride(from: 0, to: bytes.count, by: block) {
                    let part = bytes.subdata(in: start..<min(start + block, bytes.count))
                    if !TransferFiles.isZeros(part) { try put(part, at: offset + Int64(start)) }
                }
            } else {
                // A piece that an earlier try left cut short is its full length now.
                if end > old { try truncate(to: end) }
                if let bytes { try put(bytes, at: offset) } else { try empty(Int(min(end, old) - offset), at: offset) }
            }
        }

        /// Make `length` bytes of what is there zeros without taking room for them: a few bytes from the other side
        /// stand for a piece, and writing it out would fill the drive with what nobody counted.
        private func empty(_ length: Int, at offset: Int64) throws {
            var there = Data(count: length)
            let got = there.withUnsafeMutableBytes { pread(descriptor, $0.baseAddress, length, offset) }
            guard got == length else { throw TransferFiles.failure() }
            if TransferFiles.isZeros(there) { return }
            // Only whole blocks can be punched out; the ends around them are written.
            var found = stat()
            guard fstat(descriptor, &found) == 0 else { throw TransferFiles.failure() }
            let block = max(Int64(found.st_blksize), 4096)
            let (from, to) = ((offset + block - 1) / block * block, (offset + Int64(length)) / block * block)
            var hole = fpunchhole_t(fp_flags: 0, reserved: 0, fp_offset: from, fp_length: to - from)
            guard from < to, fcntl(descriptor, F_PUNCHHOLE, &hole) == 0 else {
                return try put(Data(count: length), at: offset)
            }
            try put(Data(count: Int(from - offset)), at: offset)
            try put(Data(count: Int(offset + Int64(length) - to)), at: to)
        }

        private func put(_ data: Data, at offset: Int64) throws {
            let written = data.withUnsafeBytes { pwrite(descriptor, $0.baseAddress, data.count, offset) }
            guard written == data.count else { throw TransferFiles.failure() }
        }

        /// On the drive itself, and as old as the one it is a copy of: a saved state is only taken for a disk that has
        /// not been written to since, told by its length and time.
        func finish(seconds: Int, nanoseconds: Int) throws {
            var times = [timespec](repeating: timespec(tv_sec: seconds, tv_nsec: nanoseconds), count: 2)
            guard futimens(descriptor, &times) == 0 else { throw TransferFiles.failure() }
            if fcntl(descriptor, F_FULLFSYNC) != 0 { fsync(descriptor) }
        }
    }

    static func isZeros(_ data: Data) -> Bool {
        data.withUnsafeBytes { bytes in
            guard let base = bytes.baseAddress, bytes.count > 0 else { return true }
            return base.load(as: UInt8.self) == 0 && memcmp(base, base + 1, bytes.count - 1) == 0
        }
    }

    static func failure() -> TransferError {
        if errno == ENOSPC || errno == EDQUOT {
            return .refused(String(localized: "There is not enough room for the machine."))
        }
        return .refused(String(localized: "Could not read or write a file: \(String(cString: strerror(errno)))"))
    }
}
