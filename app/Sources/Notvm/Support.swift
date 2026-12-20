import AppKit
import Foundation

/// Where to get help, which notvm this is, and where it keeps what helps find a fault.
enum Support {
    static let repository = "https://github.com/ethandadev/notvm"
    static let documentation = repository + "#readme"
    static let releases = repository + "/releases"
    static let securityPolicy = repository + "/security/policy"

    /// Where logs and reports go: the library when NOTVM_LIBRARY names one, ~/Library/Logs/notvm otherwise.
    static var logsFolder: URL {
        if let library = ProcessInfo.processInfo.environment["NOTVM_LIBRARY"], !library.isEmpty {
            return URL(fileURLWithPath: library)
        }
        return Library.crashReports
    }

    /// Where the app puts the reports it makes.
    static var reportsFolder: URL { logsFolder.appendingPathComponent("reports") }

    @MainActor static func open(_ address: String) {
        if let url = URL(string: address) { NSWorkspace.shared.open(url) }
    }

    @MainActor static func showLogs() {
        try? makePrivateFolder(logsFolder)
        NSWorkspace.shared.open(logsFolder)
    }

    /// Make `folder`, and any above it that are missing, for the user alone.
    static func makePrivateFolder(_ folder: URL) throws {
        try FileManager.default.createDirectory(
            at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    }

    /// The time, as it is written in the name of a report.
    static func stamp(_ date: Date = .now) -> String {
        let format = DateFormatter()
        // Not the user's own calendar or way of writing a date: a file's name should sort.
        format.locale = Locale(identifier: "en_US_POSIX")
        format.dateFormat = "yyyy-MM-dd-HHmmss"
        return format.string(from: date)
    }

    /// Where a new report goes: a folder in `reports` that is not there yet, as `notvm report` writes over nothing.
    static func newReport(in reports: URL = reportsFolder, at date: Date = .now) -> URL {
        let name = "notvm-report-\(stamp(date))"
        var folder = reports.appendingPathComponent(name), count = 1
        while [folder.path, folder.path + ".zip"].contains(where: FileManager.default.fileExists(atPath:)) {
            count += 1
            folder = reports.appendingPathComponent("\(name)-\(count)")
        }
        return folder
    }

    /// The lines that say which notvm this is and what it runs on, for a bug report.
    static func versionBlock(info: [String: Any]? = Bundle.main.infoDictionary) -> String {
        let version = info?["CFBundleShortVersionString"] as? String
        // `scripts/build-app.sh` writes the commit, or "unknown" where there is no git.
        let commit = info?["NotvmCommit"] as? String
        let built = commit.map { $0 == "unknown" ? "" : " (\($0))" } ?? " (development build)"
        let mac = [
            sysctl("hw.model"), sysctl("machdep.cpu.brand_string"),
            "\(ProcessInfo.processInfo.processorCount) cores", "\(ProcessInfo.processInfo.physicalMemory >> 30) GB",
        ]
        let system = [sysctl("kern.osproductversion"), sysctl("kern.osversion").map { "(\($0))" }]
        return """
            \(["notvm", version].compactMap { $0 }.joined(separator: " "))\(built)
            macOS \(system.compactMap { $0 }.joined(separator: " "))
            \(mac.compactMap { $0 }.joined(separator: ", "))
            """
    }

    private static func sysctl(_ name: String) -> String? {
        var size = 0
        guard sysctlbyname(name, nil, &size, nil, 0) == 0, size > 1 else { return nil }
        var bytes = [UInt8](repeating: 0, count: size)
        guard sysctlbyname(name, &bytes, &size, nil, 0) == 0 else { return nil }
        return String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self)
    }

    @MainActor static func copyVersion() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(versionBlock(), forType: .string)
    }

    @MainActor static func showAbout() {
        let centred = NSMutableParagraphStyle()
        centred.alignment = .center
        // The panel says "Version 0.9.0 (commit)" itself, so the credits leave that line out.
        let info = Bundle.main.infoDictionary
        let commit = (info?["NotvmCommit"] as? String).flatMap { $0 == "unknown" ? nil : $0 }
        let lines = versionBlock().split(separator: "\n", omittingEmptySubsequences: false).dropFirst()
        let credits = NSAttributedString(string: lines.joined(separator: "\n"), attributes: [
            .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize),
            .foregroundColor: NSColor.secondaryLabelColor, .paragraphStyle: centred,
        ])
        NSApp.orderFrontStandardAboutPanel(options: [
            .credits: credits,
            .applicationVersion: info?["CFBundleShortVersionString"] as? String ?? "",
            .version: commit ?? (info?["NotvmCommit"] == nil ? String(localized: "development build") : ""),
        ])
    }
}

/// What the report sheet was opened for.
struct ReportRequest: Identifiable {
    enum Mode {
        /// To open a bug report on GitHub with what the report says.
        case bug
        /// Only to save the report to a file.
        case collect
    }

    let id = UUID()
    var mode: Mode
    /// The machine it is about. Nil leaves it to the sheet, which starts with the one selected.
    var machine: UUID?
    /// Where the log and settings of a thrown-away machine were kept for its report (see `Library.keepForReport`).
    var kept: URL?

    /// The thrown-away machine, as it was kept: it is on no list any more.
    var thrownAway: Machine? {
        guard let kept, let data = try? Data(contentsOf: kept.appendingPathComponent("machines.json")),
              let list = try? JSONDecoder().decode([Machine].self, from: data) else { return nil }
        return list.first { $0.id == machine }
    }
}

/// The parts of a report that can be left out, as `notvm report --without` names them.
enum ReportPart: String, CaseIterable {
    case settings, log, serial, crashes
    case systemCrashes = "system-crashes"
    case systemLog = "system-log"
}

/// What to put in a report, as `notvm report` is told it.
struct ReportOptions {
    var machine: UUID?
    var include = Set(ReportPart.allCases)
    /// Hide the serial numbers and addresses notvm made up too.
    var hideMadeUp = false
    var screenshot = false
    var title = ""
    /// What happened, which the command reads from its input.
    var description = ""

    func arguments(out: URL, issueURL: Bool) -> [String] {
        var args = ["report"]
        if let machine { args.append(machine.uuidString) }
        args += ["--out", out.path]
        let without = ReportPart.allCases.filter { !include.contains($0) }.map(\.rawValue)
        if !without.isEmpty { args += ["--without", without.joined(separator: ",")] }
        if hideMadeUp { args.append("--hide-made-up") }
        if screenshot { args.append("--with-screenshot") }
        if !title.isEmpty { args += ["--title", title] }
        if !description.isEmpty { args += ["--description-file", "-"] }
        if issueURL { args.append("--issue-url") }
        return args
    }
}

/// What `notvm report` made: the report, and the address of a bug report filled in with what it says.
struct MadeReport: Equatable {
    var folder: URL
    var issue: URL?

    /// From what the command prints: a line `report: <path>`, and one `issue: <address>` when asked for.
    static func parse(_ output: String) -> MadeReport? {
        var folder: URL?, issue: URL?
        for line in output.split(separator: "\n") {
            if line.hasPrefix("report: ") {
                folder = URL(fileURLWithPath: String(line.dropFirst("report: ".count)))
            } else if line.hasPrefix("issue: ") {
                issue = URL(string: String(line.dropFirst("issue: ".count)))
            }
        }
        return folder.map { MadeReport(folder: $0, issue: issue) }
    }
}
