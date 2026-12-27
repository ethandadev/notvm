import Foundation

/// What is different when this code runs in the tests rather than in the app. Tests run side by side, several copies of
/// them at once on one Mac, and each is to see only what it did itself.
enum TestRun {
    /// Whether this process is one that runs tests.
    static let isOne = ["swiftpm-testing-helper", "xctest"].contains(ProcessInfo.processInfo.processName)
}

extension UserDefaults {
    /// Where the app keeps its settings: the usual place, which for the tests would be one file that every run of them
    /// on this Mac reads and writes. A test process keeps them in memory instead.
    static let app: UserDefaults = TestRun.isOne ? MemoryDefaults() : .standard
}

/// Settings of a test's own, kept in memory and nowhere else. A suite with a name of its own would be a settings file of
/// its own, and the Mac's settings service (cfprefsd) keeps a folder open for every file it is ever told of: after some
/// five hundred of them it has no file descriptor left, and no program on the Mac can save a setting.
///
/// A change is announced both ways, as the system's store does: by key-value observing, which is how `AppStorage` hears
/// of one for a key without a dot, and by the notification, which is how it hears of one for a key with a dot.
final class MemoryDefaults: UserDefaults {
    private let lock = NSLock()
    private var values: [String: Any] = [:]
    private var registered: [String: Any] = [:]

    init() {
        // The one initializer a subclass may start from. With no name, it makes no file.
        super.init(suiteName: nil)!
    }

    override func object(forKey key: String) -> Any? { lock.withLock { values[key] ?? registered[key] } }

    override func set(_ value: Any?, forKey key: String) {
        willChangeValue(forKey: key)
        lock.withLock { values[key] = value }
        didChangeValue(forKey: key)
        NotificationCenter.default.post(name: UserDefaults.didChangeNotification, object: self)
    }

    override func set(_ value: Int, forKey key: String) { set(value as Any, forKey: key) }
    override func set(_ value: Float, forKey key: String) { set(value as Any, forKey: key) }
    override func set(_ value: Double, forKey key: String) { set(value as Any, forKey: key) }
    override func set(_ value: Bool, forKey key: String) { set(value as Any, forKey: key) }
    override func set(_ url: URL?, forKey key: String) { set(url as Any?, forKey: key) }
    override func removeObject(forKey key: String) { set(nil as Any?, forKey: key) }

    // The typed readers are all overridden: the system's need not go through `object(forKey:)`.
    private func number(_ key: String) -> NSNumber? { object(forKey: key) as? NSNumber }
    override func bool(forKey key: String) -> Bool { number(key)?.boolValue ?? false }
    override func integer(forKey key: String) -> Int { number(key)?.intValue ?? 0 }
    override func float(forKey key: String) -> Float { number(key)?.floatValue ?? 0 }
    override func double(forKey key: String) -> Double { number(key)?.doubleValue ?? 0 }
    override func string(forKey key: String) -> String? { object(forKey: key) as? String }
    override func url(forKey key: String) -> URL? { object(forKey: key) as? URL }
    override func data(forKey key: String) -> Data? { object(forKey: key) as? Data }
    override func array(forKey key: String) -> [Any]? { object(forKey: key) as? [Any] }
    override func stringArray(forKey key: String) -> [String]? { object(forKey: key) as? [String] }
    override func dictionary(forKey key: String) -> [String: Any]? { object(forKey: key) as? [String: Any] }

    override func register(defaults: [String: Any]) {
        lock.withLock { registered.merge(defaults) { _, new in new } }
    }

    override func dictionaryRepresentation() -> [String: Any] {
        lock.withLock { registered.merging(values) { _, set in set } }
    }

    override func synchronize() -> Bool { true }
}
