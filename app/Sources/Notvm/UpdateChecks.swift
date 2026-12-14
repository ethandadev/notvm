import Darwin
import Foundation
import Security

// What makes an update safe to put in place. The new copy is notvm, signed by the developer who signed this one,
// notarized by Apple, newer, and able to run on this Mac; this copy is one that can be replaced; and nothing of notvm's
// is running that replacing it would disturb.

/// What a program, or a disk image, is signed as.
struct CodeIdentity: Equatable, Sendable {
    var identifier: String?
    var team: String?
    var adHoc = false
    /// Signed with a Developer ID certificate, as notvm is when it is given out.
    var developerID = false
}

enum CodeSignature {
    /// Every architecture and every program inside, and nothing out of place.
    // Single threaded, or the check waits for work it hands to other threads. On a Mac with few cores, a few checks at
    // once leave no thread to do that work, and none of them ever finishes.
    private static let strict = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSCheckNestedCode
        | kSecCSStrictValidate | kSecCSRestrictSymlinks | kSecCSSingleThreaded)
    /// Apple's own anchor, and the marks of the Developer ID intermediate and leaf certificates.
    static let developerID = """
        anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
        and certificate leaf[field.1.2.840.113635.100.6.1.13] exists
        """

    /// What a copy must satisfy to count as `team`'s: signed with that team's Developer ID and, when `identifier` is
    /// given, as that program. Nil for a team or identifier that no signature of the app's could have held.
    static func requirement(team: String, identifier: String?) -> String? {
        func plain(_ text: String) -> Bool {
            !text.isEmpty && text.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "." || $0 == "-") }
        }
        guard plain(team), identifier.map(plain) ?? true else { return nil }
        let program = identifier.map { "identifier \"\($0)\" and " } ?? ""
        return "\(program)\(developerID) and certificate leaf[subject.OU] = \"\(team)\""
    }

    /// Nil when `url` is not signed, or cannot be read.
    static func identity(of url: URL) -> CodeIdentity? {
        guard let code = code(at: url), var identity = information(code) else { return nil }
        identity.developerID = requirement(developerID).map {
            SecStaticCodeCheckValidity(code, [], $0) == errSecSuccess
        } ?? false
        return identity
    }

    /// What this running program is signed as, asked of the program itself.
    static func runningApp() -> CodeIdentity? {
        var running: SecCode?
        guard SecCodeCopySelf([], &running) == errSecSuccess, let running else { return nil }
        var onDisk: SecStaticCode?
        guard SecCodeCopyStaticCode(running, [], &onDisk) == errSecSuccess, let onDisk,
              var identity = information(onDisk) else { return nil }
        identity.developerID = requirement(developerID).map {
            SecCodeCheckValidity(running, [], $0) == errSecSuccess
        } ?? false
        return identity
    }

    /// Check that the seal of `url` holds, and that it satisfies `text` if that is given.
    static func validate(_ url: URL, requirement text: String? = nil) throws {
        guard let code = code(at: url) else { throw UpdateError.unsigned }
        var wanted: SecRequirement?
        if let text {
            guard let made = requirement(text) else { throw UpdateError.wrongDeveloper }
            wanted = made
        }
        var error: Unmanaged<CFError>?
        let status = SecStaticCodeCheckValidityWithErrors(code, strict, wanted, &error)
        error?.release()
        switch status {
        case errSecSuccess: return
        case errSecCSUnsigned: throw UpdateError.unsigned
        case errSecCSReqFailed: throw UpdateError.wrongDeveloper
        default:
            let why = SecCopyErrorMessageString(status, nil) as String?
            throw UpdateError.invalidSignature(why.map { $0.prefix(1).uppercased() + $0.dropFirst() + "." } ?? "")
        }
    }

    private static func code(at url: URL) -> SecStaticCode? {
        var code: SecStaticCode?
        return SecStaticCodeCreateWithPath(url as CFURL, [], &code) == errSecSuccess ? code : nil
    }

    private static func requirement(_ text: String) -> SecRequirement? {
        var made: SecRequirement?
        return SecRequirementCreateWithString(text as CFString, [], &made) == errSecSuccess ? made : nil
    }

    private static func information(_ code: SecStaticCode) -> CodeIdentity? {
        var found: CFDictionary?
        let wanted = SecCSFlags(rawValue: kSecCSSigningInformation)
        guard SecCodeCopySigningInformation(code, wanted, &found) == errSecSuccess,
              let values = found as? [String: Any],
              let identifier = values[kSecCodeInfoIdentifier as String] as? String else { return nil }
        let flags = (values[kSecCodeInfoFlags as String] as? NSNumber)?.uint32Value ?? 0
        return CodeIdentity(identifier: identifier, team: values[kSecCodeInfoTeamIdentifier as String] as? String,
                            adHoc: flags & SecCodeSignatureFlags.adhoc.rawValue != 0)
    }
}

/// A program of macOS's own, run with nothing to read and a limit on how long it takes.
enum SystemTool {
    static func run(_ path: String, _ arguments: [String], within seconds: Double = 120) throws
        -> (status: Int32, output: String) {
        let process = Process()
        let pipe = Pipe()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = arguments
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = pipe
        process.standardError = pipe
        try process.run()
        let late = DispatchWorkItem { process.terminate() }
        DispatchQueue.global().asyncAfter(deadline: .now() + seconds, execute: late)
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        late.cancel()
        let output = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        return (process.terminationStatus, output)
    }
}

enum Gatekeeper {
    /// Gatekeeper's own verdict, as for an app opened after downloading, and Apple's notarization asked for as well,
    /// which holds even where Gatekeeper has been turned off.
    static func assess(_ app: URL) throws {
        let verdict = try SystemTool.run("/usr/sbin/spctl", ["--assess", "--type", "execute", app.path])
        guard verdict.status == 0 else { throw UpdateError.notNotarized }
        do {
            try CodeSignature.validate(app, requirement: "notarized")
        } catch {
            throw UpdateError.notNotarized
        }
    }
}

/// A disk image mounted where only the updater looks: read-only, not shown in the Finder, and no window opened for it.
enum DiskImage {
    static func mount(_ image: URL, at folder: URL) throws {
        let result = try SystemTool.run(
            "/usr/bin/hdiutil",
            ["attach", image.path, "-readonly", "-nobrowse", "-noautoopen", "-mountpoint", folder.path])
        guard result.status == 0 else { throw UpdateError.image(result.output) }
    }

    static func unmount(_ folder: URL) {
        _ = try? SystemTool.run("/usr/bin/hdiutil", ["detach", folder.path, "-force"])
    }
}

/// What a new copy of notvm has to be.
struct AppExpectation: Equatable, Sendable {
    /// This copy's identifier and team, from its own signature.
    var identifier: String
    var team: String
    /// The release's version, which the copy must be.
    var version: AppVersion
    /// This copy's version, which the new one must be newer than.
    var newerThan: AppVersion
    /// The version of macOS this Mac runs.
    var system: AppVersion
}

enum AppCheck {
    /// Whether the signer is who this copy's own signature says it should be.
    static func signer(_ identity: CodeIdentity?, _ expected: AppExpectation) throws {
        guard let identity else { throw UpdateError.unsigned }
        guard identity.identifier == expected.identifier else { throw UpdateError.wrongApp }
        guard !identity.adHoc, identity.developerID, let team = identity.team else { throw UpdateError.notDeveloperID }
        guard team == expected.team else { throw UpdateError.wrongDeveloper }
    }

    /// Everything a new copy at `url` must pass before it is put in place, and again once it is there.
    static func app(_ url: URL, _ expected: AppExpectation,
                    gatekeeper: (URL) throws -> Void = Gatekeeper.assess) throws {
        // A folder of its own, not a link, which could point at anything on the Mac.
        let kind = try? FileManager.default.attributesOfItem(atPath: url.path)[.type] as? FileAttributeType
        guard kind == .typeDirectory else { throw UpdateError.noApp }
        try CodeSignature.validate(url)
        try signer(CodeSignature.identity(of: url), expected)
        guard let requirement = CodeSignature.requirement(team: expected.team, identifier: expected.identifier) else {
            throw UpdateError.wrongDeveloper
        }
        try CodeSignature.validate(url, requirement: requirement)
        try gatekeeper(url)
        try information(url, expected)
    }

    /// What its Info.plist says, read only once the seal that covers it has held.
    static func information(_ url: URL, _ expected: AppExpectation) throws {
        guard let info = infoPlist(url),
              info["CFBundleIdentifier"] as? String == expected.identifier else { throw UpdateError.wrongApp }
        guard let version = version(info), version == expected.version else { throw UpdateError.wrongVersion }
        guard version > expected.newerThan else { throw UpdateError.notNewer }
        if let least = info["LSMinimumSystemVersion"] as? String {
            guard let needed = AppVersion(least), needed <= expected.system else {
                throw UpdateError.needsNewerMacOS(
                    version: version.description, needed: least, have: expected.system.description)
            }
        }
    }

    /// What is about to be moved aside, read just before it is: still notvm, and older than what replaces it. The
    /// running copy's version does not tell, since `brew upgrade` or a dragged build may since have put another there.
    static func replaceable(_ url: URL, _ expected: AppExpectation) throws {
        guard let info = infoPlist(url), info["CFBundleIdentifier"] as? String == expected.identifier,
              let there = version(info), expected.version > there else { throw UpdateError.notNewer }
    }

    private static func infoPlist(_ app: URL) -> [String: Any]? {
        guard let data = try? Data(contentsOf: app.appendingPathComponent("Contents/Info.plist")) else { return nil }
        return try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any]
    }

    private static func version(_ info: [String: Any]) -> AppVersion? {
        (info["CFBundleShortVersionString"] as? String).flatMap(AppVersion.init)
    }
}

/// Why this copy of notvm is not replaced in place, when it is not. The release page is offered instead.
enum Refusal: Equatable, Sendable {
    case developmentBuild, translocated, readOnlyDisk
    case notWritable(folder: String)
    /// Known only once the new copy is here to say so.
    case needsNewerMacOS(needed: String, have: String)

    /// Nil when the app at `bundle`, signed as `identity`, can be replaced.
    static func check(_ bundle: URL, identity: CodeIdentity?) -> Refusal? {
        guard bundle.pathExtension == "app" else { return .developmentBuild }
        // macOS may run an app still where it was downloaded to from a read-only copy of its own.
        if bundle.pathComponents.contains("AppTranslocation") { return .translocated }
        if (try? bundle.resourceValues(forKeys: [.volumeIsReadOnlyKey]))?.volumeIsReadOnly == true {
            return .readOnlyDisk
        }
        guard let identity, !identity.adHoc, identity.developerID, identity.team != nil else {
            return .developmentBuild
        }
        // Replacing it moves the app itself too, which needs the right to write to both. Nothing asks for more.
        let folder = bundle.deletingLastPathComponent()
        guard FileManager.default.isWritableFile(atPath: folder.path),
              FileManager.default.isWritableFile(atPath: bundle.path) else {
            return .notWritable(folder: folder.path)
        }
        return nil
    }

    var message: String {
        switch self {
        case .developmentBuild: String(localized: """
            This copy of notvm is a development build, so it does not replace itself. The release page has the \
            latest version.
            """)
        case .translocated: String(localized: """
            macOS is running notvm from a temporary copy. Move notvm to the Applications folder and open it from \
            there to update it.
            """)
        case .readOnlyDisk: String(localized: """
            notvm is on a disk that cannot be written to, such as its disk image. Copy it to the Applications folder to \
            update it.
            """)
        case .notWritable(let folder): String(localized: """
            Replacing notvm in \(folder) would need an administrator’s password, which notvm does not ask for. The \
            release page has the latest version.
            """)
        case .needsNewerMacOS(let needed, let have):
            String(localized: "It needs macOS \(needed) or newer, and this Mac has macOS \(have).")
        }
    }
}

/// What must not be going on while notvm is replaced.
enum Blocker: Equatable, Sendable {
    case machines(Int), disk, download
    /// A notvm from inside this copy that the app does not list, such as a machine started in a terminal.
    case processes

    static func found(running: Int, busy: Int, working: Int, downloading: Int, processes: Int) -> [Blocker] {
        var found: [Blocker] = []
        if running > 0 { found.append(.machines(running)) } else if processes > 0 { found.append(.processes) }
        if busy + working > 0 { found.append(.disk) }
        if downloading > 0 { found.append(.download) }
        return found
    }

    var message: String {
        switch self {
        case .machines(let count): count == 1
            ? String(localized: "A machine is running. Shut it down to install, or do it later.")
            : String(localized: "Machines are running. Shut them down to install, or do it later.")
        case .disk: String(localized: "A disk is being worked on. Install once that is done, or later.")
        case .download: String(localized: "An installer is still downloading. Install once that is done, or later.")
        case .processes: String(localized: """
            Another program of this copy of notvm is running, such as a machine started from a terminal. Shut it down \
            to install, or do it later.
            """)
        }
    }
}

extension Library {
    /// What, as far as the app knows, stands in the way of replacing it. Views watching it follow it.
    var updateBlockers: [Blocker] {
        Blocker.found(running: running.count, busy: busy.count, working: working.count,
                      downloading: downloads.active.count, processes: 0)
    }
}

enum AppProcesses {
    /// The processes, other than this one, whose program is inside the app at `bundle`: machines and what helps them,
    /// however they were started.
    static func inside(_ bundle: URL) -> [pid_t] {
        guard let resolved = realpath(bundle.path, nil) else { return [] }
        defer { free(resolved) }
        let folder = String(cString: resolved) + "/"
        var pids = [pid_t](repeating: 0, count: Int(proc_listallpids(nil, 0)) + 64)
        let count = proc_listallpids(&pids, Int32(pids.count * MemoryLayout<pid_t>.size))
        var path = [UInt8](repeating: 0, count: 4096)
        return pids.prefix(Int(max(count, 0))).filter { pid in
            guard pid > 0, pid != getpid() else { return false }
            let length = proc_pidpath(pid, &path, UInt32(path.count))
            return length > 0 && String(decoding: path.prefix(Int(length)), as: UTF8.self).hasPrefix(folder)
        }
    }
}
