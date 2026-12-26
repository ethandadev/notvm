import Foundation
import SwiftUI
import Testing

@testable import Notvm

/// A folder of its own for a test.
private func scratch() throws -> URL {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("report-tests-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    return folder
}

private func mode(of url: URL) -> Int? {
    (try? FileManager.default.attributesOfItem(atPath: url.path))?[.posixPermissions] as? Int
}

private func text(_ url: URL) -> String? {
    try? String(contentsOf: url, encoding: .utf8)
}

private func write(_ words: String, to url: URL) throws {
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data(words.utf8).write(to: url)
}

/// A program that stands in for notvm, running `script` in the folder it is in.
private func stub(_ script: String, in folder: URL) throws -> URL {
    let program = folder.appendingPathComponent("notvm-\(UUID().uuidString)")
    try write("#!/bin/sh\ncd \"$(dirname \"$0\")\"\n\(script)\n", to: program)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
    return program
}

/// A library in `folder`, which the user's is never read for, with its logs kept apart as the app keeps them.
@MainActor private func library(in folder: URL) -> Library {
    setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.machineLogs = folder.appendingPathComponent("Logs/notvm/machines")
    return library
}

@Test func theReportCommandIsGivenWhatTheSheetAsksFor() {
    let out = URL(fileURLWithPath: "/tmp/notvm report")
    #expect(ReportOptions().arguments(out: out, issueURL: false) == ["report", "--out", "/tmp/notvm report"])
    let id = UUID()
    var options = ReportOptions(machine: id)
    options.include = [.log, .crashes, .systemCrashes]
    options.hideMadeUp = true
    options.screenshot = true
    options.title = "It stopped"
    options.description = "It stopped when I closed the lid."
    #expect(options.arguments(out: out, issueURL: true) == [
        "report", id.uuidString, "--out", "/tmp/notvm report", "--without", "settings,serial,system-log",
        "--hide-made-up", "--with-screenshot", "--title", "It stopped", "--description-file", "-", "--issue-url",
    ])
    // Named as `notvm report --without` takes them.
    #expect(ReportPart.allCases.map(\.rawValue)
        == ["settings", "log", "serial", "crashes", "system-crashes", "system-log"])
}

@Test func whatTheReportCommandPrintsIsRead() {
    let both = MadeReport.parse("report: /Users/a b/notvm-report-1\nissue: https://github.com/x?a=b%20c\n")
    #expect(both == MadeReport(folder: URL(fileURLWithPath: "/Users/a b/notvm-report-1"),
                               issue: URL(string: "https://github.com/x?a=b%20c")))
    #expect(MadeReport.parse("something else\nreport: /tmp/r.zip\n")?.folder.path == "/tmp/r.zip")
    #expect(MadeReport.parse("report: /tmp/r.zip\n")?.issue == nil)
    #expect(MadeReport.parse("issue: https://github.com/x\n") == nil)
    #expect(MadeReport.parse("") == nil)
}

@Test func theFilledInIssueIsShownFieldByFieldAsItWasEncoded() throws {
    // As `notvm report` encodes a value: all but letters, digits and -._~ become their bytes.
    func encoded(_ value: String) throws -> String {
        let plain = CharacterSet(charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
        return try #require(value.addingPercentEncoding(withAllowedCharacters: plain))
    }
    let said = "C++ & 100% = broken?\nZweite Zeile: ü ✓ #1"
    let url = try #require(URL(string: "https://github.com/ethandadev/notvm/issues/new?template=bug_report.yml"
        + "&title=\(try encoded("a+b c"))&what-happened=\(try encoded(said))&how=\(try encoded("command line"))&new=x"))
    #expect(ReportView.fields(of: url) == [
        .init(label: "Title", value: "a+b c"), .init(label: "What happened", value: said),
        .init(label: "Started from", value: "command line"), .init(label: "new", value: "x"),
    ])
    // What would not read beside its name goes under it: more than a line, or more than a line holds.
    #expect(ReportView.fields(of: url).map(\.long) == [false, true, false, false])
    #expect(ReportView.Field(label: "Title", value: String(repeating: "a", count: 61)).long)
    #expect(ReportView.Field(label: "Settings", value: "cores: 6\n\nmemory: 8 GB").lines == 3)
}

@Test func theVersionBlockSaysWhichNotvmAndWhichMac() {
    let lines = Support.versionBlock(info: ["CFBundleShortVersionString": "0.5.0", "NotvmCommit": "763dbe1abcde"])
        .components(separatedBy: "\n")
    #expect(lines.count == 3)
    #expect(lines[0] == "notvm 0.5.0 (763dbe1abcde)")
    // As `notvm report` writes it.
    #expect(lines[1].wholeMatch(of: #/macOS \d+(\.\d+)* \(\w+\)/#) != nil, "\(lines[1])")
    #expect(lines[2].hasSuffix(" GB") && lines[2].contains(" cores, "))
    let first = { (info: [String: Any]?) in Support.versionBlock(info: info).components(separatedBy: "\n")[0] }
    // Built where there is no git, and run from a checkout without being made into an app.
    #expect(first(["CFBundleShortVersionString": "0.5.0", "NotvmCommit": "unknown"]) == "notvm 0.5.0")
    #expect(first(["CFBundleShortVersionString": "0.5.0"]) == "notvm 0.5.0 (development build)")
    #expect(first(nil) == "notvm (development build)")
}

@Test func aNewReportIsGivenANameThatNothingHas() throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    var parts = DateComponents(calendar: Calendar(identifier: .gregorian), year: 2026, month: 12, day: 14)
    (parts.hour, parts.minute, parts.second) = (9, 5, 7)
    let date = try #require(parts.date)
    let first = Support.newReport(in: folder, at: date)
    #expect(first.lastPathComponent == "notvm-report-2026-12-14-090507")
    try write("", to: URL(fileURLWithPath: first.path + ".zip"))
    let second = Support.newReport(in: folder, at: date)
    #expect(second.lastPathComponent == "notvm-report-2026-12-14-090507-2")
    try FileManager.default.createDirectory(at: second, withIntermediateDirectories: true)
    #expect(Support.newReport(in: folder, at: date).lastPathComponent == "notvm-report-2026-12-14-090507-3")
}

@Test @MainActor func onlyAFileIsReadAsAMachinesConsole() throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let id = UUID()
    let log = library.machineLogs.appendingPathComponent("\(id.uuidString).log")
    try write("booted\r\n", to: log)
    library.loadConsole(id)
    #expect(library.consoles[id] == "booted\n")

    // A link to another file.
    let other = folder.appendingPathComponent("other")
    try write("another file", to: other)
    try FileManager.default.removeItem(at: log)
    try FileManager.default.createSymbolicLink(at: log, withDestinationURL: other)
    library.loadConsole(id)
    #expect(library.consoles[id] == "booted\n")

    // A pipe, which would be waited for. Something is written should anybody read it, so that this ends either way.
    try FileManager.default.removeItem(at: log)
    try #require(mkfifo(log.path, 0o600) == 0)
    Thread.detachNewThread {
        for _ in 0..<100 {
            let pipe = open(log.path, O_WRONLY | O_NONBLOCK)
            if pipe >= 0 {
                // The reader may be gone by now, which is not to end the tests.
                _ = fcntl(pipe, F_SETNOSIGPIPE, 1)
                _ = write(pipe, "from a pipe", 11)
                close(pipe)
                return
            }
            usleep(20_000)
        }
    }
    library.loadConsole(id)
    #expect(library.consoles[id] == "booted\n")
}

@Test @MainActor func eachRunOfAMachineKeepsItsLogAndTheOneBefore() throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let id = UUID()
    let new = library.machineLogs.appendingPathComponent("\(id.uuidString).log")
    let previous = library.machineLogs.appendingPathComponent("\(id.uuidString).previous.log")
    let old = library.folder.appendingPathComponent("\(id.uuidString).log")
    // Where the app used to keep it counts while there is nothing else.
    try write("from an earlier version", to: old)
    #expect(library.log(of: id) == old)

    func run(_ words: String) throws {
        let file = try #require(library.openLog(of: id))
        try file.write(contentsOf: Data(words.utf8))
        try file.close()
    }
    try run("first")
    #expect(library.log(of: id) == new && text(new) == "first")
    #expect(text(library.previousLog(of: id)) == "from an earlier version")
    #expect(!FileManager.default.fileExists(atPath: old.path))
    #expect(mode(of: new) == 0o600 && mode(of: previous) == 0o600)
    #expect(mode(of: library.machineLogs) == 0o700 && mode(of: library.machineLogs.deletingLastPathComponent()) == 0o700)

    try run("")
    #expect(text(new) == "" && text(previous) == "first")
    // A start that failed wrote nothing: the run before it is still the one before.
    try run("third")
    #expect(text(new) == "third" && text(previous) == "first")

    // Removing the machine takes all of them.
    try write("old again", to: old)
    #expect(library.logFiles(of: id).filter { FileManager.default.fileExists(atPath: $0.path) }.count == 3)
    let disk = folder.appendingPathComponent("m.img")
    try write("disk", to: disk)
    let added = try #require(library.add(disk: disk))
    try write("log", to: library.machineLogs.appendingPathComponent("\(added.uuidString).log"))
    try write("log", to: library.machineLogs.appendingPathComponent("\(added.uuidString).previous.log"))
    library.remove(added)
    #expect(library.logFiles(of: added).allSatisfy { !FileManager.default.fileExists(atPath: $0.path) })
}

@Test @MainActor func aMachineThatStopsWithAnErrorIsOfferedForAReport() throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let disk = folder.appendingPathComponent("m.img")
    try write("disk", to: disk)
    let id = try #require(library.add(disk: disk))

    library.ended(id, status: 0)
    #expect(library.problem == nil && library.problemMachine == nil)
    library.ended(id, status: 1)
    #expect(library.problem != nil && library.problemMachine == id && library.problemKept == nil)
    // Another message takes the first one's report with it.
    library.problem = "Could not start another."
    #expect(library.problemMachine == nil)
    library.ended(id, status: 1)
    library.problem = nil
    #expect(library.problemMachine == nil)
}

@Test @MainActor func aThrownAwayMachineThatFailedCanStillBeReported() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    library.moveToTrash = { try FileManager.default.removeItem(at: $0) }
    library.crashFolder = folder.appendingPathComponent("Crashes")
    library.launch = { _, _ in true }
    let other = folder.appendingPathComponent("other.img")
    try write("disk", to: other)
    let kept = try #require(library.add(disk: other))
    let image = folder.appendingPathComponent("live.iso")
    try write("iso", to: image)

    func fail() async throws -> (machine: Machine, kept: URL, crash: URL) {
        let id = try #require(await library.tryOut(image))
        let machine = try #require(library.machines.first { $0.id == id })
        let crash = library.crashFolder.appendingPathComponent("disk-\(id.uuidString).txt")
        try write("crash", to: crash)
        try write("earlier", to: library.machineLogs.appendingPathComponent("\(id.uuidString).previous.log"))
        try write("[notvm] a crash report is in \(crash.path)\n",
                  to: library.machineLogs.appendingPathComponent("\(id.uuidString).log"))
        try write("names", to: library.folder.appendingPathComponent("\(id.uuidString).profile"))
        library.loadConsole(id)
        library.ended(id, status: 1)
        #expect(!library.machines.contains { $0.id == id })
        #expect(library.problemMachine == id)
        return (machine, try #require(library.problemKept), crash)
    }

    let first = try await fail()
    defer { try? FileManager.default.removeItem(at: first.kept) }
    // The crash report its console named, though the console went with the machine.
    #expect(library.crashReport?.lastPathComponent == first.crash.lastPathComponent)
    let id = first.machine.id.uuidString
    #expect(mode(of: first.kept) == 0o700)
    #expect(text(first.kept.appendingPathComponent("\(id).log"))?.contains("crash report") == true)
    #expect(text(first.kept.appendingPathComponent("\(id).previous.log")) == "earlier")
    #expect(text(first.kept.appendingPathComponent("\(id).profile")) == "names")
    // Laid out as a library, with the machine first and the others for their names to be taken out.
    let list = try JSONDecoder().decode(
        [Machine].self, from: Data(contentsOf: first.kept.appendingPathComponent("machines.json")))
    #expect(list.map(\.id) == [first.machine.id, kept])
    let request = ReportRequest(mode: .bug, machine: first.machine.id, kept: first.kept)
    #expect(request.thrownAway?.id == first.machine.id)

    // Dismissed, the message leaves it for the report to use; replaced, it takes it along.
    library.problem = nil
    #expect(FileManager.default.fileExists(atPath: first.kept.path))
    library.discardKept(first.kept)
    #expect(!FileManager.default.fileExists(atPath: first.kept.path))
    let second = try await fail()
    library.problem = "Something else."
    #expect(!FileManager.default.fileExists(atPath: second.kept.path))
}

@Test func theDebugLogIsForOneMachineOrForAll() throws {
    var machine = Machine(name: "l", system: .linux, disk: "l.img")
    func arguments(verbose: Bool = false) -> [String] {
        machine.arguments(firmware: "efi.fd", capture: "net.pcap", verbose: verbose)
    }
    #expect(!arguments().contains("--verbose"))
    #expect(arguments(verbose: true).contains("--verbose"))
    machine.advanced.debugLog = true
    machine.advanced.options = "--no-audio"
    #expect(arguments().filter { $0 == "--verbose" }.count == 1)
    // Before the developer's own options, which count over the rest.
    #expect(arguments(verbose: true).suffix(2) == ["--verbose", "--no-audio"])

    // A list saved before there was a debug log still reads.
    let saved = try JSONEncoder().encode(machine.advanced)
    var fields = try #require(JSONSerialization.jsonObject(with: saved) as? [String: Any])
    fields["debugLog"] = nil
    let read = try JSONDecoder().decode(Machine.Developer.self, from: JSONSerialization.data(withJSONObject: fields))
    #expect(read.debugLog == nil && read.options == "--no-audio")
}

@Test @MainActor func aReportIsAskedOfNotvmAndItsAnswerRead() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let program = try stub("""
        printf '%s\\n' "$@" > arguments
        case "$*" in *--description-file*) cat > said ;; esac
        echo "$NOTVM_LIBRARY" > library
        head -c 200000 /dev/zero >&2
        echo "report: $PWD/made"
        echo "issue: https://github.com/x?title=t"
        """, in: folder)
    var options = ReportOptions(machine: UUID())
    options.description = "It stopped."
    let kept = folder.appendingPathComponent("kept")
    let made = try await library.makeReport(
        options, to: folder.appendingPathComponent("out"), kept: kept, issueURL: true, program: program)
    #expect(made.folder.lastPathComponent == "made" && made.issue?.absoluteString == "https://github.com/x?title=t")
    #expect(text(folder.appendingPathComponent("said")) == "It stopped.")
    // A thrown-away machine's own library.
    #expect(text(folder.appendingPathComponent("library")) == kept.path + "\n")
    #expect(text(folder.appendingPathComponent("arguments"))?.components(separatedBy: "\n").dropLast()
        == options.arguments(out: folder.appendingPathComponent("out"), issueURL: true)[...])

    // What goes wrong is for the sheet to say, and is not the app's problem.
    let failing = try stub("echo 'notvm: cannot write the report: no room' >&2; exit 1", in: folder)
    await #expect {
        _ = try await library.makeReport(ReportOptions(), to: folder, issueURL: false, program: failing)
    } throws: { $0.localizedDescription == "Cannot write the report: no room" }
    await #expect(throws: ReportFailure.self) {
        _ = try await library.makeReport(
            ReportOptions(), to: folder, issueURL: false, program: folder.appendingPathComponent("not there"))
    }
    #expect(library.problem == nil)
}

@Test @MainActor func aSavedReportReplacesAFileOnlyOnceItIsMade() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let library = library(in: folder)
    let file = folder.appendingPathComponent("chosen.zip")
    try write("the old one", to: file)
    let failing = try stub("echo 'notvm: cannot write the report: no room' >&2; exit 1", in: folder)
    await #expect(throws: ReportFailure.self) {
        _ = try await library.saveReport(ReportOptions(), as: file, program: failing)
    }
    #expect(text(file) == "the old one")

    // It is asked for elsewhere, by a name that ends in .zip, and nothing is there yet.
    let program = try stub("""
        case "$3" in *.zip) test ! -e "$3" || exit 1 ;; *) exit 1 ;; esac
        printf new > "$3"
        echo "$3" > where
        echo "report: $3"
        """, in: folder)
    let given = Task { try await library.saveReport(ReportOptions(), as: file, program: program) }
    given.cancel()
    #expect(try await given.value == false)
    #expect(text(file) == "the old one")

    #expect(try await library.saveReport(ReportOptions(), as: file, program: program))
    #expect(text(file) == "new" && mode(of: file) == 0o600)
    let apart = try #require(text(folder.appendingPathComponent("where"))).trimmingCharacters(in: .newlines)
    #expect(apart != file.path && !FileManager.default.fileExists(atPath: apart))

    // Where there was nothing, and never over a folder.
    let new = folder.appendingPathComponent("new.zip")
    #expect(try await library.saveReport(ReportOptions(), as: new, program: program))
    #expect(text(new) == "new")
    await #expect(throws: ReportFailure.self) {
        _ = try await library.saveReport(ReportOptions(), as: folder, program: program)
    }
    #expect(text(file) == "new")
}

@Test func aReportIsZippedWithOnlyWhatIsLeftInIt() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let report = folder.appendingPathComponent("notvm-report-1")
    for name in ["summary.txt", "machine/log.txt", "system.txt", ".DS_Store"] {
        try write(name, to: report.appendingPathComponent(name))
    }
    func names(_ zip: URL) async -> Set<String> {
        let listed = await Library.execute(URL(fileURLWithPath: "/usr/bin/zipinfo"), ["-1", zip.path])
        return Set((listed?.out ?? "").split(separator: "\n").filter { !$0.hasSuffix("/") }.map(String.init))
    }
    let first = try await Library.zip(report: report)
    #expect(first.lastPathComponent == "notvm-report-1.zip" && mode(of: first) == 0o600)
    #expect(await names(first) == [
        "notvm-report-1/summary.txt", "notvm-report-1/machine/log.txt", "notvm-report-1/system.txt",
    ])
    // Taken out after a first try at opening the issue.
    try FileManager.default.removeItem(at: report.appendingPathComponent("machine/log.txt"))
    let second = try await Library.zip(report: report)
    #expect(await names(second) == ["notvm-report-1/summary.txt", "notvm-report-1/system.txt"])
    await #expect(throws: ReportFailure.self) {
        _ = try await Library.zip(report: folder.appendingPathComponent("gone"))
    }
}

@Test func theFilesOfAReportAreListedTheSummaryFirst() throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    for name in ["machine/log.txt", "summary.txt", "crashes/crash-1.txt", ".DS_Store", "machine/.DS_Store"] {
        try write(name, to: folder.appendingPathComponent(name))
    }
    let items = ReportView.items(in: folder)
    #expect(items.map(\.name) == ["summary.txt", "crashes/crash-1.txt", "machine/log.txt"])
    #expect(items.map(\.size) == ["summary.txt", "crashes/crash-1.txt", "machine/log.txt"].map(\.utf8.count))
}

/// With the command itself, so that the two agree on the options, what is printed and the address. Run with:
///
///     NOTVM_CLI=$PWD/../target/debug/notvm swift test --filter theAppAndTheCommandAgree
///
/// It is given a home and a library of its own, and leaves out macOS's logs, so that nothing of the user's is read
/// into the report.
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_CLI"]?.isEmpty == false))
@MainActor func theAppAndTheCommandAgreeOnAReport() async throws {
    let folder = try scratch()
    defer { try? FileManager.default.removeItem(at: folder) }
    let program = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_CLI"] ?? "")
    let library = library(in: folder)
    let disk = folder.appendingPathComponent("quux.img")
    try write("disk", to: disk)
    let id = try #require(library.add(disk: disk))
    var machine = try #require(library.machines.first)
    machine.advanced.debugLog = true
    library.update(machine)
    try write("[notvm] one line\nnotvm: something failed\n", to: library.log(of: id).deletingLastPathComponent()
        .appendingPathComponent("\(id.uuidString).log"))

    var environment = ProcessInfo.processInfo.environment
    environment["HOME"] = folder.appendingPathComponent("home").path
    // As the app without NOTVM_LIBRARY reads it: the list and the logs of this test.
    environment["NOTVM_LIBRARY"] = library.machineLogs.path
    try FileManager.default.createDirectory(at: library.machineLogs, withIntermediateDirectories: true)
    try FileManager.default.copyItem(at: library.folder.appendingPathComponent("machines.json"),
                                     to: library.machineLogs.appendingPathComponent("machines.json"))

    var options = ReportOptions(machine: id)
    options.include.subtract([.systemCrashes, .systemLog])
    options.hideMadeUp = true
    options.screenshot = true
    options.description = "C++ & 100% = broken? ü\n" + String(repeating: "Then it did it again. ", count: 400)
    let out = folder.appendingPathComponent("notvm-report-test")
    let result = await Library.execute(
        program, options.arguments(out: out, issueURL: true), environment: environment,
        input: Data(options.description.utf8))
    let done = try #require(result)
    #expect(done.status == 0, "\(done.err)")
    let made = try #require(MadeReport.parse(done.out))
    #expect(made.folder.standardizedFileURL.path == out.standardizedFileURL.path)

    let items = ReportView.items(in: made.folder)
    #expect(items.first?.name == "summary.txt")
    #expect(items.contains { $0.name == "machine/log.txt" })
    let issue = try #require(made.issue)
    #expect(issue.absoluteString.count <= 5000)
    let fields = Dictionary(uniqueKeysWithValues: ReportView.fields(of: issue).map { ($0.label, $0.value) })
    #expect(fields["What happened"]?.hasPrefix("C++ & 100% = broken? ü\nThen it did it again.") == true)
    #expect(fields["What happened"]?.hasSuffix("(the rest is in the attached report)") == true)
    #expect(fields["Title"] == "C++ & 100% = broken? ü")
    #expect(fields["notvm version"]?.isEmpty == false && fields["Started from"] == "command line")

    // Thrown away: its disk and its place on the list are gone, and the command reads what was kept of it.
    try write("a picture", to: library.folder.appendingPathComponent("\(id.uuidString).png"))
    let kept = try #require(library.keepForReport(machine))
    defer { library.discardKept(kept) }
    library.remove(id)
    try FileManager.default.removeItem(at: disk)
    environment["NOTVM_LIBRARY"] = kept.path
    let again = folder.appendingPathComponent("notvm-report-thrown")
    let second = try #require(await Library.execute(
        program, options.arguments(out: again, issueURL: true), environment: environment,
        input: Data(options.description.utf8)))
    #expect(second.status == 0, "\(second.err)")
    let names = ReportView.items(in: again).map(\.name)
    #expect(["machine/settings.txt", "machine/log.txt", "machine/screen.png"].allSatisfy(names.contains), "\(names)")
}
