import Foundation

/// Put what was written to the file or folder at `path` on the drive itself, past its cache, so that a loss of power
/// does not take it. A folder's is which names are in it. It can take a while: not for Swift's cooperative threads.
func putOnTheDrive(_ path: String) throws {
    func failure() -> Error { POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
    let descriptor = open(path, O_RDONLY)
    guard descriptor >= 0 else { throw failure() }
    defer { close(descriptor) }
    if fcntl(descriptor, F_FULLFSYNC) == 0 { return }
    // Only where there is no such thing: an error of the drive may be told only once, and `fsync` would then succeed.
    guard [ENOTSUP, ENOTTY, EINVAL].contains(errno), fsync(descriptor) == 0 else { throw failure() }
}
