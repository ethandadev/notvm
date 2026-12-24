import SwiftUI
import Testing

@testable import Notvm

@Test @MainActor func theLastStepsButtonSaysWhatItWillDo() {
    func title(_ readiness: OnboardingView.Readiness) -> String {
        OnboardingView.readyTitle(readiness, system: .linux, pick: .debian)
    }
    func offer(_ bytes: Int64?, kept: Bool = false) -> Downloads.Offer {
        OnboardingSnapshots.offer(bytes ?? 0, kept: kept).with(bytes: bytes)
    }
    #expect(title(.form) == "Make a Debian Machine")
    #expect(title(.looking) == "Looking up the newest installer…")
    #expect(title(.offered(offer(700_000_000), fits: true)) == "Download 700 MB and Make")
    #expect(title(.offered(offer(nil), fits: true)) == "Download and Make")
    #expect(title(.offered(offer(700_000_000, kept: true), fits: true)) == "Make")
    #expect(title(.coming) == "Show the Download")
}

extension Downloads.Offer {
    fileprivate func with(bytes: Int64?) -> Downloads.Offer {
        Downloads.Offer(file: file, url: url, checksum: checksum, bytes: bytes, kept: kept)
    }
}

/// The welcome in a window that is never ordered in, driven as VoiceOver drives it.
@MainActor
@Suite struct TheLastStepOfTheWelcome {
    private func press(_ label: String, in element: Any) -> Bool {
        guard let element = element as? NSObject else { return false }
        func value(_ key: String) -> Any? {
            element.responds(to: NSSelectorFromString(key)) ? element.value(forKey: key) : nil
        }
        if value("accessibilityRole") as? String == NSAccessibility.Role.button.rawValue,
           value("accessibilityLabel") as? String == label,
           (value("isAccessibilityEnabled") as? Bool ?? true) {
            element.perform(NSSelectorFromString("accessibilityPerformPress"))
            return true
        }
        return (value("accessibilityChildren") as? [Any] ?? []).contains { press(label, in: $0) }
    }

    private func eventually(_ condition: () -> Bool) async throws {
        let start = ContinuousClock.now
        while !condition(), ContinuousClock.now - start < .seconds(30) { try await Task.sleep(for: .milliseconds(20)) }
    }

    /// The welcome on its last step with Debian picked, in a library and settings of its own, asking `lookUp` for what
    /// the distributor has.
    private func welcome(
        _ lookUp: @escaping @MainActor (Installer) async throws -> Downloads.Offer,
        _ body: (Library, NSView) async throws -> Void
    ) async throws {
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("welcome-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        setenv("NOTVM_LIBRARY", scratch.path, 1)
        let suite = "notvm-welcome-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
        NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                                     with: NSNumber(value: true), with: "AXEnhancedUserInterface")
        let library = Library()
        library.preferredInstaller = Installer.all[0].id
        library.downloads.lookUp = lookUp
        library.downloads.freeBytes = { _ in 1 << 40 }
        library.downloads.showInDock = { _ in }
        let hosting = NSHostingView(rootView: OnboardingView(step: .ready, film: nil)
            .environment(library)
            .defaultAppStorage(store))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 720, height: 540), styleMask: [.titled],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        defer { window.contentView = NSView() }
        hosting.layoutSubtreeIfNeeded()
        try await body(library, hosting)
    }

    @Test func notNowCallsTheLookUpOff() async throws {
        let debian = Installer.all[0].id
        var asked: [String] = []
        try await welcome({ installer in
            asked.append(installer.id)
            try await Task.sleep(for: .seconds(600))
            throw CancellationError()
        }) { library, view in
            try await eventually { library.downloads.states[debian] == .finding && !asked.isEmpty }
            #expect(library.downloads.states[debian] == .finding)
            #expect(asked == [debian])
            try await eventually { press("Not Now", in: view) }
            try await eventually { library.downloads.states[debian] == nil && library.downloads.active.isEmpty }
            #expect(library.downloads.states[debian] == nil)
            #expect(library.downloads.active.isEmpty)
        }
    }

    @Test func theButtonDownloadsWhatItNamedAndGoesToAllMachines() async throws {
        let debian = Installer.all[0]
        // Nothing listens there, so the transfer ends at once without leaving this Mac.
        let offer = Downloads.Offer(file: "debian.iso", url: URL(string: "http://127.0.0.1:9/debian.iso")!,
                                    checksum: nil, bytes: 700_000_000, kept: false)
        try await welcome({ _ in offer }) { library, view in
            library.downloads.notices = Notices()
            library.notify = { _, _, _ in }
            try await eventually { library.downloads.states[debian.id] == .offered(offer) }
            try await eventually { press("Download 700 MB and Make", in: view) }
            #expect(library.page == .overview)
            // Under the name the welcome offered, with the usual settings.
            #expect(library.downloads.asked[debian.id] == Downloads.Request(
                installer: debian, file: "debian.iso", bytes: 700_000_000))
        }
    }

    @Test func theWelcomeStaysWhenTheDownloadNoLongerFits() async throws {
        let debian = Installer.all[0]
        let offer = Downloads.Offer(file: "debian.iso", url: URL(string: "http://127.0.0.1:9/debian.iso")!,
                                    checksum: nil, bytes: 700_000_000, kept: false)
        try await welcome({ _ in offer }) { library, view in
            try await eventually { library.downloads.states[debian.id] == .offered(offer) }
            library.page = .installers
            library.downloads.freeBytes = { _ in 1 }
            try await eventually { press("Download 700 MB and Make", in: view) }
            try await Task.sleep(for: .milliseconds(300))
            #expect(library.downloads.macFree == 1, "the button was not pressed")
            #expect(library.page == .installers)
            #expect(library.downloads.asked.isEmpty)
            #expect(library.preferredInstaller == debian.id)
        }
    }
}

@Test @MainActor func aFileDroppedOnTheWelcomeIsTakenByItsKindAndItsName() {
    func dropped(_ names: [String]) -> (String, Machine.System)? {
        OnboardingView.dropped(names.map { URL(fileURLWithPath: "/tmp/\($0)") })
            .map { ($0.file.lastPathComponent, $0.system) }
    }
    #expect(dropped(["Win11_Arm64.iso"])?.1 == .windows)
    #expect(dropped(["notes.txt", "debian-13-arm64.ISO"])?.0 == "debian-13-arm64.ISO")
    #expect(dropped(["UniversalMac_26_Restore.ipsw"])?.1 == .macos)
    #expect(dropped(["miniroot80.img"])?.1 == .custom)
    #expect(dropped(["cloud.qcow2"])?.1 == .linux)
    #expect(dropped(["old.vmdk"]) != nil)
    #expect(dropped(["notes.txt", "a.zip"]) == nil)
    #expect(OnboardingView.dropped([URL(string: "https://example.org/a.iso")!]) == nil)
    // Every system takes an image of the user's own, which is what a drop picks.
    for system in Machine.System.allCases { #expect(Pick.choices(for: system).contains(.ownImage)) }
    #expect(ReadyPage.fileWords(URL(fileURLWithPath: "/tmp/a.iso")) == "Installing from “a.iso”.")
    #expect(ReadyPage.fileWords(URL(fileURLWithPath: "/tmp/a.qcow2")) == "Starts with a copy of the disk in “a.qcow2”.")
}

@Test @MainActor func aCloudImageCalledARawDiskIsSaidToBeCopied() throws {
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("cloud-\(UUID().uuidString).img")
    defer { try? FileManager.default.removeItem(at: file) }
    try Data([0x51, 0x46, 0x49, 0xfb, 0, 0, 0, 3]).write(to: file)
    #expect(ReadyPage.fileWords(file) == "Starts with a copy of the disk in “\(file.lastPathComponent)”.")
}

@Test @MainActor func theLineUnderADownloadUnderWayDoesNotAskForItToBeMade() {
    #expect(ReadyPage.laterWords(.coming).hasPrefix("This installer is already downloading."))
    #expect(!ReadyPage.laterWords(.looking).contains("Make it now"))
    #expect(ReadyPage.laterWords(.form).hasPrefix("Make it now"))
}
