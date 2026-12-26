import AppKit
import Foundation
import SwiftUI
import Testing

@testable import Notvm

@Suite(.serialized) struct AutoSnapshotTests {
    private func date(_ text: String) -> Date {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd HH:mm:ss"
        return formatter.date(from: text)!
    }

    @Test func theAppsOwnSnapshotsAreNamedForWhenAndWhy() throws {
        let name = AutoSnapshots.name(.restore, at: date("2026-12-15 10:00:05"))
        #expect(name == "auto-2026-12-15_10.00.05-restore")
        // Accepted by `notvm snapshot`: letters, digits, dots, dashes and underscores.
        #expect(name.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "._-".contains($0)) })
        let parsed = try #require(AutoSnapshots.parse(name))
        #expect(parsed.reason == .restore && parsed.date == date("2026-12-15 10:00:05"))
        #expect(AutoSnapshots.parse("auto-2026-12-15_10.00.05-lunch") == nil)
        #expect(AutoSnapshots.parse("before-postgres-17") == nil)
        #expect(AutoSnapshots.parse("auto-nonsense-grow") == nil)
        #expect(SnapshotsView.title(of: "before-postgres-17") == "before-postgres-17")
        #expect(SnapshotsView.title(of: name).hasPrefix("Before a restore"))
    }

    @Test func onlyTheOldestOfEachKindPastTheNumberKeptGoAndNothingAPersonMade() {
        let restore = (1...5).map { AutoSnapshots.name(.restore, at: date("2026-12-0\($0) 09:00:00")) }
        let grow = (1...2).map { AutoSnapshots.name(.grow, at: date("2026-11-0\($0) 09:00:00")) }
        let scheduled = AutoSnapshots.name(.scheduled, at: date("2026-10-01 09:00:00"))
        let mine = ["my-snapshot", "before-restore", "auto-lunch", "2026-12-01_09.00.00"]
        let all = (mine + restore + grow + [scheduled]).shuffled()
        #expect(AutoSnapshots.toPrune(all, keep: 3) == Array(restore.prefix(2)))
        #expect(AutoSnapshots.toPrune(all, keep: 1) == (Array(restore.prefix(4)) + [grow[0]]).sorted())
        #expect(AutoSnapshots.toPrune(all, keep: 5).isEmpty)
        // Never none at all.
        #expect(AutoSnapshots.toPrune(restore, keep: 0).count == 4)
        #expect(AutoSnapshots.toPrune([], keep: 3).isEmpty)
    }

    @Test func aSnapshotsSizeIsWhatItsFileTakes() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("sizes-\(UUID().uuidString)")
        let disk = dir.appendingPathComponent("d.img")
        try FileManager.default.createDirectory(at: URL(fileURLWithPath: disk.path + ".snapshots"), withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try Data(count: 100_000).write(to: URL(fileURLWithPath: disk.path + ".snapshots/big"))
        #expect((Library.snapshotSize(of: disk.path, named: "big") ?? 0) >= 100_000)
        #expect(Library.snapshotSize(of: disk.path, named: "nothing") == nil)
    }

    /// A library whose `notvm` is a script that keeps snapshots as files and a log of what it was asked.
    @MainActor private func library(in dir: URL) throws -> (Library, Machine) {
        let helpers = dir.appendingPathComponent("target/release")
        try FileManager.default.createDirectory(at: helpers, withIntermediateDirectories: true)
        let tool = helpers.appendingPathComponent("notvm")
        let script = """
            #!/bin/sh
            d="$2.snapshots"; mkdir -p "$d"
            echo "$3 $4" >> "$2.log"
            [ "$3" = save ] && [ -f "$2.fail" ] && { echo 'notvm: no room for it' >&2; exit 1; }
            case "$3" in
            save) echo data > "$d/$4" ;;
            delete) rm -f "$d/$4" ;;
            list) ls "$d" ;;
            esac
            """
        try Data(script.utf8).write(to: tool)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
        setenv("NOTVM_ROOT", dir.path, 1)
        let library = Library()
        library.schedulesItself = false
        unsetenv("NOTVM_ROOT")
        let disk = dir.appendingPathComponent("disk.img")
        try Data(count: 10).write(to: disk)
        let id = try #require(library.add(disk: disk))
        return (library, try #require(library.machines.first { $0.id == id }))
    }

    private func log(of machine: Machine) -> [String] {
        ((try? String(contentsOfFile: machine.disk + ".log", encoding: .utf8)) ?? "")
            .split(separator: "\n").map(String.init)
    }

    @MainActor @Test func aRestoreIsPrecededByASnapshotAndTheOldestOnesGo() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("auto-restore-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir); UserDefaults.standard.removeObject(forKey: Settings.autoSnapshots) }
        let (library, machine) = try library(in: dir)
        UserDefaults.standard.set(true, forKey: Settings.autoSnapshots)
        UserDefaults.standard.removeObject(forKey: Settings.autoSnapshotsKept)
        let folder = URL(fileURLWithPath: machine.disk + ".snapshots")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let old = (1...3).map { AutoSnapshots.name(.restore, at: date("2025-01-0\($0) 09:00:00")) }
        for name in old + ["mine"] { try Data("x".utf8).write(to: folder.appendingPathComponent(name)) }

        await library.snapshot("restore", "mine", of: machine)

        let calls = log(of: machine)
        let saved = try #require(calls.first)
        #expect(saved.hasPrefix("save auto-") && saved.hasSuffix("-restore"))
        #expect(calls.contains("restore mine"))
        #expect(calls.contains("delete \(old[0])"))
        #expect(calls.firstIndex(of: "delete \(old[0])")! < calls.firstIndex(of: "restore mine")!)
        let left = try FileManager.default.contentsOfDirectory(atPath: folder.path).sorted()
        #expect(left.count == 4 && left.contains("mine") && !left.contains(old[0]))
        #expect(library.snapshots[machine.id]?.contains("mine") == true)
        #expect(library.snapshotSizes[machine.id]?["mine"] != nil)

        // Turned off, nothing is taken first.
        UserDefaults.standard.set(false, forKey: Settings.autoSnapshots)
        try FileManager.default.removeItem(atPath: machine.disk + ".log")
        await library.snapshot("restore", "mine", of: machine)
        #expect(log(of: machine).filter { $0.hasPrefix("save") }.isEmpty)
        #expect(log(of: machine).contains("restore mine"))
    }

    @MainActor @Test func anAutomaticSnapshotWithANoteIsNeverLetGoOf() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("auto-noted-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let (library, machine) = try library(in: dir)
        let folder = URL(fileURLWithPath: machine.disk + ".snapshots")
        let state = folder.appendingPathComponent(".state")
        try FileManager.default.createDirectory(at: state, withIntermediateDirectories: true)
        let old = (1...4).map { AutoSnapshots.name(.restore, at: date("2025-01-0\($0) 09:00:00")) }
        for name in old { try Data("x".utf8).write(to: folder.appendingPathComponent(name)) }
        try Data("last good state\n".utf8).write(to: state.appendingPathComponent("\(old[0]).note"))

        // Past the number kept, the oldest without a note goes.
        _ = await library.autoSnapshot(machine, .restore)
        #expect(!log(of: machine).contains("delete \(old[0])"))
        #expect(log(of: machine).contains("delete \(old[1])"))

        let usage = DiskUsage.measure(disk: machine.disk, secondDisk: nil,
                                      snapshots: library.snapshots[machine.id] ?? [], snapshotSizes: [:])
        #expect(usage.automatic.count == 3 && !usage.automatic.contains(old[0]))
        await library.deleteAutomaticSnapshots(of: machine)
        #expect(library.snapshots[machine.id] == [old[0]])
    }

    @MainActor @Test func aSnapshotKeepsTheMachinesLastPictureAndLosesItWhenDeleted() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("pictures-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let (library, machine) = try library(in: dir)
        // No picture yet: the snapshot is made without one.
        await library.snapshot("save", "first", of: machine)
        #expect(!FileManager.default.fileExists(atPath: SnapshotPictures.file(disk: machine.disk, name: "first").path))
        #expect(library.snapshotPictures[machine.id]?["first"] == nil)

        // A real PNG as the machine's last picture of its screen.
        let png = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 3, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
            isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)?.representation(using: .png, properties: [:]))
        try png.write(to: library.picture(of: machine.id))
        await library.snapshot("save", "second", of: machine)
        let kept = SnapshotPictures.file(disk: machine.disk, name: "second")
        #expect(FileManager.default.fileExists(atPath: kept.path))
        #expect(library.snapshotPictures[machine.id]?["second"] != nil)
        // The picture is not a snapshot: the list holds the two names and nothing else.
        #expect(library.snapshots[machine.id] == ["first", "second"])

        await library.snapshot("delete", "second", of: machine)
        #expect(!FileManager.default.fileExists(atPath: kept.path))
        #expect(library.snapshotPictures[machine.id]?["second"] == nil)
    }

    @MainActor @Test func restoringTheOldestAutoSnapshotDoesNotPruneItFirst() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("auto-keep-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir); UserDefaults.standard.removeObject(forKey: Settings.autoSnapshots) }
        let (library, machine) = try library(in: dir)
        UserDefaults.standard.set(true, forKey: Settings.autoSnapshots)
        UserDefaults.standard.removeObject(forKey: Settings.autoSnapshotsKept)
        let folder = URL(fileURLWithPath: machine.disk + ".snapshots")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let old = (1...3).map { AutoSnapshots.name(.restore, at: date("2025-01-0\($0) 09:00:00")) }
        for name in old { try Data("x".utf8).write(to: folder.appendingPathComponent(name)) }

        // The oldest is the one to go back to, and the new snapshot would push it past the three kept.
        await library.snapshot("restore", old[0], of: machine)

        let calls = log(of: machine)
        #expect(calls.contains("restore \(old[0])"))
        #expect(!calls.contains("delete \(old[0])"))
        #expect(FileManager.default.fileExists(atPath: folder.appendingPathComponent(old[0]).path))
    }

    @MainActor @Test func aSnapshotThatCannotBeTakenStopsTheRestoreAndTheGrowing() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("auto-fail-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir); UserDefaults.standard.removeObject(forKey: Settings.autoSnapshots) }
        let (library, machine) = try library(in: dir)
        UserDefaults.standard.set(true, forKey: Settings.autoSnapshots)
        try Data().write(to: URL(fileURLWithPath: machine.disk + ".fail"))
        await library.snapshot("restore", "mine", of: machine)
        #expect(!log(of: machine).contains("restore mine"))
        #expect(library.problem?.contains("room") == true)
        await library.growSafely(machine, toGigabytes: 2)
        #expect(DiskSpace(machine.disk)?.size == 10)
        #expect(library.activity[machine.id] == nil)

        // With room again, the disk grows after its snapshot.
        try FileManager.default.removeItem(atPath: machine.disk + ".fail")
        await library.growSafely(machine, toGigabytes: 2)
        #expect(log(of: machine).contains { $0.hasPrefix("save auto-") && $0.hasSuffix("-grow") })
        #expect(DiskSpace(machine.disk)?.size == 2 << 30)
    }

    @Test func aScheduledSnapshotIsDueOnceTheIntervalHasPassed() {
        let now = date("2026-12-15 10:00:00")
        #expect(SnapshotSchedule.isDue(last: nil, now: now, interval: .daily))
        #expect(!SnapshotSchedule.isDue(last: nil, now: now, interval: .never))
        #expect(!SnapshotSchedule.isDue(last: now - 3600, now: now, interval: .daily))
        #expect(SnapshotSchedule.isDue(last: now - 24 * 3600, now: now, interval: .daily))
        #expect(!SnapshotSchedule.isDue(last: now - 6 * 24 * 3600, now: now, interval: .weekly))
        #expect(SnapshotSchedule.isDue(last: now - 7 * 24 * 3600, now: now, interval: .weekly))
        // Only the schedule's own snapshots say when the last was.
        let names = [AutoSnapshots.name(.scheduled, at: now - 5000), AutoSnapshots.name(.scheduled, at: now - 100),
                     AutoSnapshots.name(.restore, at: now - 10), "mine"]
        #expect(SnapshotSchedule.last(in: names) == now - 100)
        #expect(SnapshotSchedule.last(in: ["mine"]) == nil)
    }

    @Test func onlyAMachineThatIsOffAndKeepsItsChangesIsSnapshotted() {
        let machine = Machine(name: "m", system: .linux, disk: "/d.img")
        #expect(SnapshotSchedule.eligible(machine, running: false, busy: false))
        #expect(!SnapshotSchedule.eligible(machine, running: true, busy: false))
        #expect(!SnapshotSchedule.eligible(machine, running: false, busy: true))
        var other = machine
        other.disposable = true
        #expect(!SnapshotSchedule.eligible(other, running: false, busy: false))
        #expect(!SnapshotSchedule.eligible(Machine(name: "m", system: .macos, disk: "/d.img"), running: false, busy: false))
    }

    @MainActor @Test func machinesThatAreOffAreSnapshottedOnTheScheduleAndNotBefore() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("scheduled-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer {
            try? FileManager.default.removeItem(at: dir)
            for key in [Settings.scheduledSnapshots, Settings.autoSnapshotsKept] { UserDefaults.standard.removeObject(forKey: key) }
        }
        let (library, machine) = try library(in: dir)
        func saves() -> Int { log(of: machine).filter { $0.hasPrefix("save auto-") && $0.hasSuffix("-scheduled") }.count }
        let start = date("2026-12-15 10:00:00")
        UserDefaults.standard.set("never", forKey: Settings.scheduledSnapshots)
        await library.takeScheduledSnapshots(now: start)
        #expect(saves() == 0)

        UserDefaults.standard.set("daily", forKey: Settings.scheduledSnapshots)
        UserDefaults.standard.set(2, forKey: Settings.autoSnapshotsKept)
        await library.takeScheduledSnapshots(now: start)
        #expect(saves() == 1 && library.activity[machine.id] == nil)
        // Not again within the day.
        await library.takeScheduledSnapshots(now: start + 3600)
        #expect(saves() == 1)
        await library.takeScheduledSnapshots(now: start + 25 * 3600)
        #expect(saves() == 2)
        // Only the latest two are kept.
        await library.takeScheduledSnapshots(now: start + 50 * 3600)
        #expect(saves() == 3)
        #expect(library.snapshots[machine.id]?.count == 2)
        #expect(log(of: machine).contains("delete " + AutoSnapshots.name(.scheduled, at: start)))
    }

    @MainActor @Test func aScheduledSnapshotThatFailsIsNotShownAndIsTriedAgainAnHourOn() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("scheduled-fail-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir); UserDefaults.standard.removeObject(forKey: Settings.scheduledSnapshots) }
        let (library, machine) = try library(in: dir)
        UserDefaults.standard.set("daily", forKey: Settings.scheduledSnapshots)
        try Data().write(to: URL(fileURLWithPath: machine.disk + ".fail"))
        func tries() -> Int { log(of: machine).filter { $0.hasPrefix("save") }.count }
        let start = date("2026-12-15 10:00:00")
        // What is already up, a crash report included, stays up.
        library.problem = "a crash"
        library.crashReport = dir.appendingPathComponent("crash.txt")
        await library.takeScheduledSnapshots(now: start)
        #expect(tries() == 1 && library.problem == "a crash" && library.crashReport != nil)
        #expect(library.scheduledFailures[machine.id]?.isEmpty == false)
        library.problem = nil
        await library.takeScheduledSnapshots(now: start + 600)
        #expect(tries() == 1)
        await library.takeScheduledSnapshots(now: start + 3700)
        #expect(tries() == 2 && library.problem == nil)
        // The next one that works takes the warning away.
        try FileManager.default.removeItem(at: URL(fileURLWithPath: machine.disk + ".fail"))
        await library.takeScheduledSnapshots(now: start + 7400)
        #expect(tries() == 3 && library.scheduledFailures[machine.id] == nil)
        // Nor is it still said once the schedule is turned off.
        library.scheduledFailures[machine.id] = "no room"
        library.apply([:])
        #expect(library.scheduledFailures[machine.id] != nil)
        UserDefaults.standard.set("never", forKey: Settings.scheduledSnapshots)
        library.apply([:])
        #expect(library.scheduledFailures.isEmpty)
    }
}

@Suite(.serialized) struct DiskUsageTests {
    @Test func aDiskIsMeasuredByWhatItHoldsAndWhatItTakes() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("usage-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        // A disk of a gigabyte with a megabyte written to it: the rest is a hole, which takes no room.
        let disk = dir.appendingPathComponent("d.img")
        FileManager.default.createFile(atPath: disk.path, contents: nil)
        let file = try FileHandle(forWritingTo: disk)
        try file.truncate(atOffset: 1 << 30)
        try file.seek(toOffset: 0)
        file.write(Data(repeating: 7, count: 1 << 20))
        try file.close()
        let second = dir.appendingPathComponent("second.img")
        try Data(count: 4096).write(to: second)
        let auto = AutoSnapshots.name(.restore, at: .now)
        let usage = DiskUsage.measure(
            disk: disk.path, secondDisk: second.path, snapshots: [auto, "mine"],
            snapshotSizes: [auto: 3_000_000, "mine": 5_000_000])
        #expect(usage.parts.map(\.id) == ["disk", "second"])
        #expect(usage.parts[0].virtual == 1 << 30)
        #expect(usage.parts[0].actual >= 1 << 20 && usage.parts[0].actual < 8 << 20)
        #expect(usage.virtualTotal == (1 << 30) + 4096)
        #expect(usage.snapshotBytes == 8_000_000 && usage.snapshotCount == 2 && usage.automatic == [auto])
        #expect(usage.actualTotal == usage.parts[0].actual + usage.parts[1].actual + 8_000_000)
        // A disk that is not there (an unplugged drive) is left out, not made up.
        let gone = DiskUsage.measure(disk: dir.appendingPathComponent("gone.img").path, secondDisk: nil, snapshots: [], snapshotSizes: [:])
        #expect(gone.parts.isEmpty && gone.actualTotal == 0)
    }

    @MainActor @Test func theAppsOwnSnapshotsCanBeDeletedAndNoOthers() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("usage-delete-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir.appendingPathComponent("target/release"), withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let tool = dir.appendingPathComponent("target/release/notvm")
        let script = """
            #!/bin/sh
            d="$2.snapshots"; mkdir -p "$d"
            case "$3" in
            delete) rm -f "$d/$4" ;;
            list) ls "$d" ;;
            esac
            """
        try Data(script.utf8).write(to: tool)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        setenv("NOTVM_LIBRARY", dir.appendingPathComponent("lib").path, 1)
        setenv("NOTVM_ROOT", dir.path, 1)
        let library = Library()
        library.schedulesItself = false
        unsetenv("NOTVM_ROOT")
        let disk = dir.appendingPathComponent("disk.img")
        try Data(count: 10).write(to: disk)
        let id = try #require(library.add(disk: disk))
        let machine = try #require(library.machines.first { $0.id == id })
        let folder = URL(fileURLWithPath: disk.path + ".snapshots")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let names = [AutoSnapshots.name(.restore, at: .now), AutoSnapshots.name(.grow, at: .now - 5), "mine", "before-restore"]
        for name in names { try Data("x".utf8).write(to: folder.appendingPathComponent(name)) }

        await library.deleteAutomaticSnapshots(of: machine)
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).sorted() == ["before-restore", "mine"])
        #expect(library.snapshots[id] == ["before-restore", "mine"] && library.activity[id] == nil)
    }
}

@Suite struct SnapshotOrderTests {
    private func day(_ offset: Int) -> Date { Date(timeIntervalSince1970: 1_800_000_000 + Double(offset) * 86_400) }

    @Test func snapshotsAreListedNewestFirstAndThoseWithoutATimeLast() {
        let dates = ["old": day(0), "new": day(5), "mid": day(2)]
        #expect(SnapshotOrder.newestFirst(["mid", "unknown", "old", "new"], dates: dates)
            == ["new", "mid", "old", "unknown"])
        // The same time is told apart by name, so the order never shuffles.
        #expect(SnapshotOrder.newestFirst(["b", "a"], dates: ["a": day(1), "b": day(1)]) == ["a", "b"])
        #expect(SnapshotOrder.newestFirst([], dates: [:]).isEmpty)
    }

    @Test func theAppsOwnSnapshotsAreDatedByTheirNameAndOthersByTheirFile() throws {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd HH:mm:ss"
        let when = try #require(formatter.date(from: "2026-12-15 10:00:05"))
        let name = AutoSnapshots.name(.grow, at: when)
        #expect(SnapshotOrder.date(disk: "/nowhere/d.img", name: name) == when)
        #expect(SnapshotOrder.date(disk: "/nowhere/d.img", name: "mine") == nil)

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("dated-\(UUID().uuidString)")
        let disk = dir.appendingPathComponent("d.img")
        try FileManager.default.createDirectory(at: URL(fileURLWithPath: disk.path + ".snapshots"), withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        try Data(count: 10).write(to: URL(fileURLWithPath: disk.path + ".snapshots/mine"))
        let made = try #require(SnapshotOrder.date(disk: disk.path, name: "mine"))
        #expect(abs(made.timeIntervalSinceNow) < 120)
    }

    @Test func aSuggestedNameIsTheDayAndAWordThatIsNotTaken() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let first = SnapshotOrder.suggestedName(now: now, existing: [])
        #expect(first.hasPrefix("2027-") || first.hasPrefix("2026-") || first.hasPrefix("2025-"))
        #expect(first.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "-".contains($0)) })
        // Stable for the same moment, and different once that name is taken.
        #expect(SnapshotOrder.suggestedName(now: now, existing: []) == first)
        let second = SnapshotOrder.suggestedName(now: now, existing: [first])
        #expect(second != first)
        // Every word used up: a number keeps it free.
        let used = SnapshotOrder.words.map { word in first.split(separator: "-").prefix(3).joined(separator: "-") + "-" + word }
        let last = SnapshotOrder.suggestedName(now: now, existing: used)
        #expect(!used.contains(last))
    }

    @Test func timeIsSaidInWordsAndInFull() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let text = SnapshotOrder.relative(now.addingTimeInterval(-7200), now: now)
        #expect(!text.isEmpty)
        // One just taken is not “in 0 seconds”.
        #expect(!SnapshotOrder.relative(now, now: now).contains("0"))
        #expect(!SnapshotOrder.absolute(now).isEmpty)
    }
}

@MainActor @Test func theTreeOpensWhereTheCurrentSnapshotIsInSight() async throws {
    let names = (1...12).map { "s\($0)" }
    let parents = Dictionary(uniqueKeysWithValues: zip(names.dropFirst(), names))
    let places = SnapshotTree.places(names, parents: parents)
    #expect(SnapshotTree.opening(places, current: "s1") == 0)
    #expect(SnapshotTree.opening(places, current: "s12") == 1)
    #expect(SnapshotTree.opening(places, current: nil) == 1)

    // In a window narrower than the tree. The current one is read after the tree is first shown, as on the page.
    func tree(_ current: String?) -> some View {
        SnapshotTreeView(names: names, parents: parents, current: current, dates: [:], pictures: [:], notes: [:]) { _ in
            EmptyView()
        }
    }
    let host = NSHostingView(rootView: tree(nil))
    let window = NSWindow(contentRect: NSRect(x: -3000, y: -3000, width: 400, height: 220), styleMask: .titled,
                          backing: .buffered, defer: false)
    window.contentView = host
    defer { window.contentView = NSView() }
    func scrolled() -> CGFloat? {
        var waiting: [NSView] = [host]
        while let view = waiting.popLast() {
            if let scroll = view as? NSScrollView { return scroll.contentView.bounds.minX }
            waiting += view.subviews
        }
        return nil
    }
    // Where the newest and the sixth stand: twelve cards of 128 with 24 between them, in 400.
    let end: CGFloat = 12 * 128 + 11 * 24 - 400
    func settles(at x: CGFloat) async throws -> Bool {
        for _ in 0..<100 {
            host.layoutSubtreeIfNeeded()
            if let now = scrolled(), abs(now - x) < 2 { return true }
            try await Task.sleep(for: .milliseconds(20))
        }
        return false
    }
    #expect(try await settles(at: end), "\(String(describing: scrolled()))")
    host.rootView = tree("s6")
    #expect(try await settles(at: end * 5 / 11), "\(String(describing: scrolled()))")
}
