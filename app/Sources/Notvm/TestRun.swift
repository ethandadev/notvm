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

    /// Whether the system's store would keep `value`: it takes property lists only, and raises for anything else.
    static func keeps(_ value: Any) -> Bool { PropertyListSerialization.propertyList(value, isValidFor: .binary) }

    override func set(_ value: Any?, forKey key: String) {
        if let value { precondition(Self.keeps(value), "\(key) is not a property list value") }
        willChangeValue(forKey: key)
        lock.withLock { values[key] = value }
        didChangeValue(forKey: key)
        NotificationCenter.default.post(name: UserDefaults.didChangeNotification, object: self)
    }

    override func set(_ value: Int, forKey key: String) { set(value as Any, forKey: key) }
    override func set(_ value: Float, forKey key: String) { set(value as Any, forKey: key) }
    override func set(_ value: Double, forKey key: String) { set(value as Any, forKey: key) }
    override func set(_ value: Bool, forKey key: String) { set(value as Any, forKey: key) }
    /// A URL is not a property list: the system's store keeps a file's as its path, and any other archived.
    override func set(_ url: URL?, forKey key: String) {
        set(url.flatMap { url -> Any? in
            url.isFileURL ? (url.path as NSString).abbreviatingWithTildeInPath
                : try? NSKeyedArchiver.archivedData(withRootObject: url as NSURL, requiringSecureCoding: true)
        }, forKey: key)
    }
    override func removeObject(forKey key: String) { set(nil as Any?, forKey: key) }

    // The typed readers are all overridden: the system's need not go through `object(forKey:)`. Like the system's,
    // they read a number out of a string and a string out of a number.
    private func scalar<T>(_ key: String, _ number: KeyPath<NSNumber, T>, _ text: KeyPath<NSString, T>) -> T? {
        let value = object(forKey: key)
        return (value as? NSNumber)?[keyPath: number] ?? (value as? String).map { ($0 as NSString)[keyPath: text] }
    }
    override func bool(forKey key: String) -> Bool { scalar(key, \.boolValue, \.boolValue) ?? false }
    override func integer(forKey key: String) -> Int { scalar(key, \.intValue, \.integerValue) ?? 0 }
    override func float(forKey key: String) -> Float { scalar(key, \.floatValue, \.floatValue) ?? 0 }
    override func double(forKey key: String) -> Double { scalar(key, \.doubleValue, \.doubleValue) ?? 0 }
    override func string(forKey key: String) -> String? {
        let value = object(forKey: key)
        return value as? String ?? (value as? NSNumber)?.stringValue
    }
    override func url(forKey key: String) -> URL? {
        switch object(forKey: key) {
        case let path as String: URL(fileURLWithPath: (path as NSString).expandingTildeInPath)
        case let data as Data: try? NSKeyedUnarchiver.unarchivedObject(ofClass: NSURL.self, from: data) as URL?
        default: nil
        }
    }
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
