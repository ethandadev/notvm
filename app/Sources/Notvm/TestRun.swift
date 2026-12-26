import Foundation

/// What is different when this code runs in the tests rather than in the app. Tests run side by side, several copies of
/// them at once on one Mac, and each is to see only what it did itself.
enum TestRun {
    /// Whether this process is one that runs tests.
    static let isOne = ["swiftpm-testing-helper", "xctest"].contains(ProcessInfo.processInfo.processName)
    /// Where a test process keeps the app's settings: a file of its own, taken away when it ends.
    static let preferences = (NSTemporaryDirectory() as NSString).appendingPathComponent("notvm-tests-\(getpid())")
}

extension UserDefaults {
    /// Where the app keeps its settings: the usual place, which for the tests would be one file that every run of them
    /// on this Mac reads and writes.
    static let app: UserDefaults = {
        guard TestRun.isOne, let own = UserDefaults(suiteName: TestRun.preferences) else { return .standard }
        atexit {
            UserDefaults.app.removePersistentDomain(forName: TestRun.preferences)
            // The emptied file stays behind otherwise, one for every run.
            UserDefaults.app.synchronize()
            unlink(TestRun.preferences + ".plist")
        }
        return own
    }()
}
