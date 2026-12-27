import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// The calls that tell the Mac's settings service of a settings file. `nil` names nothing new: it is what
/// `MemoryDefaults` itself starts from.
private func settingsTheMacKeeps() throws -> Regex<AnyRegexOutput> {
    // No `\b` before a name: to this engine `store.addSuite` is one word, with no boundary inside it.
    try Regex(#"suiteName\s*:(?!\s*nil\b)|(set|remove)PersistentDomain|persistentDomain\s*\(|"#
              + #"addSuite\s*\(|CFPreferences[A-Z]"#)
}

/// Put together from halves, so that this file is not itself what the sources are searched for.
@Test func theSourcesAreSearchedForEveryCallThatMakesASettingsFile() throws {
    let forbidden = try settingsTheMacKeeps()
    for (call, rest) in [("UserDefaults(suite", "Name: name)"), ("store.setPersistent", "Domain([:], forName: name)"),
                         ("store.removePersistent", "Domain(forName: name)"), ("store.persistent", "Domain(forName: name)"),
                         ("store.add", "Suite(named: name)"), ("CFPreferences", "SetAppValue(key, value, name)")] {
        #expect((call + rest).contains(forbidden), "\(call + rest) was let through")
    }
    #expect(!("super.init(suite" + "Name: nil)").contains(forbidden))
}

/// The Mac's settings service keeps a folder open for every settings file it is ever told of, until it has none left to
/// open and no program on the Mac can save a setting. A suite with a new name is a new file, so a test that wants
/// settings of its own takes a `MemoryDefaults`.
@Test func noSettingsSuiteIsMadeByName() throws {
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../..").standardized
    let forbidden = try settingsTheMacKeeps()
    var read = 0
    var found: [String] = []
    for folder in ["Sources", "Tests", "QuickLook"] {
        let files = try #require(FileManager.default.enumerator(at: app.appendingPathComponent(folder),
                                                                includingPropertiesForKeys: nil))
        for case let file as URL in files where file.pathExtension == "swift" {
            read += 1
            for (number, line) in try String(contentsOf: file, encoding: .utf8).split(
                separator: "\n", omittingEmptySubsequences: false).enumerated() where line.contains(forbidden) {
                found.append("\(file.lastPathComponent):\(number + 1)")
            }
        }
    }
    #expect(read > 100, "the sources were not found under \(app.path)")
    #expect(found.isEmpty, "settings the Mac keeps, in \(found.sorted().joined(separator: ", "))")
}

@Test func theTestsKeepTheAppsSettingsInMemory() {
    #expect(UserDefaults.app is MemoryDefaults)
}

@Test func settingsInMemoryReadBackAsTheyWereSet() {
    let store = MemoryDefaults()
    #expect(store.object(forKey: "a") == nil)
    store.set(true, forKey: "a")
    store.set(7, forKey: "b")
    store.set("seven", forKey: "c")
    store.set(["x"], forKey: "d")
    store.set(Data([1]), forKey: "e")
    #expect(store.bool(forKey: "a") && store.integer(forKey: "a") == 1)
    #expect(store.integer(forKey: "b") == 7 && store.double(forKey: "b") == 7)
    #expect(store.string(forKey: "c") == "seven")
    #expect(store.stringArray(forKey: "d") == ["x"])
    #expect(store.data(forKey: "e") == Data([1]))
    store.removeObject(forKey: "a")
    store.set(nil, forKey: "b")
    #expect(store.object(forKey: "a") == nil && store.object(forKey: "b") == nil)
    #expect(MemoryDefaults().object(forKey: "c") == nil, "one store's settings were seen in another")
}

@Test func settingsInMemoryAreTakenAndConvertedAsTheSystemsAre() {
    let store = MemoryDefaults()
    store.set("12", forKey: "number")
    store.set("YES", forKey: "yes")
    store.set(5, forKey: "five")
    #expect(store.integer(forKey: "number") == 12 && store.double(forKey: "number") == 12)
    #expect(store.bool(forKey: "yes"))
    #expect(store.string(forKey: "five") == "5")

    for url in [URL(fileURLWithPath: "/private/var/a file"), URL(string: "https://example.com/a?b=c")!] {
        store.set(url, forKey: "url")
        #expect(store.url(forKey: "url") == url)
        #expect(MemoryDefaults.keeps(store.object(forKey: "url")!))
    }
    store.set(nil as URL?, forKey: "url")
    #expect(store.object(forKey: "url") == nil)

    #expect(MemoryDefaults.keeps(["a": [Data(), Date(), 1.5, true]] as [String: Any]))
    #expect(!MemoryDefaults.keeps(UUID()))
    #expect(!MemoryDefaults.keeps([URL(fileURLWithPath: "/")]))
}

/// What the tests that draw and press need: a view that reads a setting is drawn again when the setting changes, and
/// what a view sets is in the store.
/// A key with a dot is heard of in another way than one without.
@MainActor @Test(arguments: ["word", "word.dotted"])
func aViewHearsOfASettingChangedInMemory(key: String) async throws {
    struct Reader: View {
        @AppStorage private var word: String
        let seen: (String) -> Void
        init(key: String, seen: @escaping (String) -> Void) {
            _word = AppStorage(wrappedValue: "unset", key)
            self.seen = seen
        }
        var body: some View {
            seen(word)
            return Text(word).onChange(of: word) { if word == "changed" { word = "answered" } }
        }
    }
    let store = MemoryDefaults()
    var seen: [String] = []
    let hosting = NSHostingView(rootView: Reader(key: key) { seen.append($0) }.defaultAppStorage(store))
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 100, height: 100), styleMask: [.titled],
                          backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = hosting
    defer { window.contentView = NSView() }
    hosting.layoutSubtreeIfNeeded()
    #expect(seen.last == "unset")

    store.set("changed", forKey: key)
    let start = ContinuousClock.now
    while seen.last != "answered", ContinuousClock.now - start < .seconds(10) {
        try await Task.sleep(for: .milliseconds(20))
    }
    #expect(seen.last == "answered")
    #expect(store.string(forKey: key) == "answered")
}
