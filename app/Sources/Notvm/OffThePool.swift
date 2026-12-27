import Foundation

/// Work that waits (mounting a disk image, copying an app, reading a picture with Vision) on a thread of its own.
/// Swift's cooperative threads are as many as the Mac has cores, so a few of these waiting at once would leave nothing
/// to run what they wait for.
func offTheCooperativePool<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        DispatchQueue.global(qos: .userInitiated).async { continuation.resume(with: Result { try work() }) }
    }
}
