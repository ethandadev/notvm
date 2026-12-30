import AppKit
import os

/// What a machine is started with, starting it, and what is said when it ends.
extension Library {
    /// The program and firmware inside the app, or those of a checkout when there are none (`swift run`), or when
    /// `NOTVM_ROOT` asks for them.
    var binary: URL {
        binaryOverride ?? bundled("Contents/Helpers/notvm") ?? root.appendingPathComponent("target/release/notvm")
    }

    /// Whether the programs come from a checkout being worked on, whose owner can build them, rather than from inside a
    /// copy of the app that was given out.
    var fromCheckout: Bool {
        ProcessInfo.processInfo.environment["NOTVM_ROOT"] != nil
            || Bundle.main.object(forInfoDictionaryKey: "NotvmRoot") != nil || Bundle.main.bundleURL.pathExtension != "app"
    }
    /// The program that runs macOS machines.
    var macBinary: URL { bundled("Contents/Helpers/notvm-mac") ?? root.appendingPathComponent("target/release/notvm-mac") }
    private func program(for machine: Machine) -> URL { machine.system == .macos ? macBinary : binary }
    private var firmware: URL {
        bundled("Contents/Resources/notvm-efi.fd") ?? root.appendingPathComponent("artifacts/notvm-efi.fd")
    }

    private func bundled(_ path: String) -> URL? {
        guard ProcessInfo.processInfo.environment["NOTVM_ROOT"] == nil else { return nil }
        let file = Bundle.main.bundleURL.appendingPathComponent(path)
        return FileManager.default.fileExists(atPath: file.path) ? file : nil
    }

    /// Where the machines of the private network meet. The engine makes it, closed to anyone else.
    var lanFolder: URL { store.deletingLastPathComponent().appendingPathComponent("lan") }

    /// What Start runs, for pasting into a terminal.
    func identityFile(of id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).profile")
    }

    /// Put the machine's hardware names, if it has any of its own, where `arguments` points.
    private func writeIdentity(of machine: Machine) throws {
        guard let text = machine.hardwareProfile else { return }
        try text.write(to: identityFile(of: machine.id), atomically: true, encoding: .utf8)
    }

    private func arguments(_ machine: Machine, bridge: String? = nil) -> [String] {
        let named = machine.hardwareProfile != nil
        let arguments = machine.arguments(
            firmware: firmware.path, capture: capture(of: machine.id).path,
            identity: named ? identityFile(of: machine.id).path : nil, window: Immersion.options(for: machine) + (machine.safeStart == true ? [] : density),
            verbose: UserDefaults.app.bool(forKey: Settings.debugLog), lan: lanFolder.path, bridge: bridge)
        return Unattended.adding(answerDrive(of: machine.id), to: arguments)
    }

    /// The density the machine's screen says it has: twice the usual on a Retina display, so that the system in it
    /// draws things at a size that can be read, as the Mac does.
    private var density: [String] {
        let scale = NSScreen.main?.backingScaleFactor ?? 1
        return scale > 1 ? ["--dpi", String(Int(110 * scale))] : []
    }

    /// Put the command on the clipboard, with what it needs to work when pasted into a terminal. With `bridge`, the
    /// command that starts the machine on that network instead, as an administrator.
    func copyCommandLine(_ machine: Machine, to pasteboard: NSPasteboard = .general, bridge: String? = nil) {
        let machine = forgettingOutgrownSize(machine)
        do {
            try writeIdentity(of: machine)
        } catch {
            problem = String(localized: "Cannot write the machine’s hardware names: \(error.localizedDescription)")
            return
        }
        pasteboard.clearContents()
        let command = commandLine(machine, bridge: bridge)
        pasteboard.setString(bridge == nil ? command : "sudo " + command, forType: .string)
        Notices.shared.post(String(localized: "Command copied"), symbol: "doc.on.doc")
    }

    private static func environment(for machine: Machine) -> [String: String] {
        guard machine.system != .windows && machine.graphics && machine.acceleration else { return [:] }
        return machine.vulkan == true ? ["NOTVM_3D": "1", "NOTVM_VULKAN": "1"] : ["NOTVM_3D": "1"]
    }

    func commandLine(_ machine: Machine, bridge: String? = nil) -> String {
        let set = Self.environment(for: machine).sorted { $0.key < $1.key }.map { "\($0.key)=\($0.value) " }.joined()
        let words = [program(for: machine).path] + arguments(machine, bridge: bridge)
        return set + words.map { word in
            word.allSatisfy { $0.isLetter || $0.isNumber || "-_./:".contains($0) }
                ? word : "'" + word.replacingOccurrences(of: "'", with: "'\\''") + "'"
        }.joined(separator: " ")
    }

    /// Whether any notvm, started from here or not, holds the disk.
    static func inUse(_ disk: String) -> Bool {
        let descriptor = open(disk, O_RDONLY)
        guard descriptor >= 0 else { return false }
        defer { close(descriptor) }
        if flock(descriptor, LOCK_SH | LOCK_NB) != 0 { return true }
        flock(descriptor, LOCK_UN)
        return false
    }

    /// Why the log of a machine could not be made: mostly that there is no room for it.
    func cannotLog(_ id: UUID, writing: (URL) throws -> Void = { try Data([0]).write(to: $0) }) -> String {
        let trial = machineLogs.appendingPathComponent(".\(UUID().uuidString).log")
        defer { try? FileManager.default.removeItem(at: trial) }
        do {
            try writing(trial)
        } catch where Self.saysFull(error) {
            return String(localized: "There is no room left for its log. Free up some space, then try again.")
        } catch {}
        return String(localized: "Cannot write \(log(of: id).path).")
    }

    /// Start a machine, or say why not as the problem. False if it was not started, which with no new problem is
    /// because it is started already or its disk is being worked on.
    @discardableResult
    func start(_ machine: Machine, unattended: Bool = false, safe: Bool = false) -> Bool {
        guard processes[machine.id] == nil, !busy.contains(machine.id) else { return false }
        let cannot = String(localized: "Cannot start “\(machine.name)”")
        guard machine.template != true else {
            alert(cannot, String(localized: "It is a template. Make a new machine from it, or turn off “Use as a template” to change it."))
            return false
        }
        guard FileManager.default.fileExists(atPath: machine.disk) else {
            let disk = (machine.disk as NSString).abbreviatingWithTildeInPath
            alert(cannot, String(localized: "Its disk file is missing: \(disk). Move the file back, or remove this machine."))
            return false
        }
        guard !Self.inUse(machine.disk) else {
            alert(cannot, String(localized: "It is already running."))
            return false
        }
        for needed in (machine.system == .macos ? [macBinary] : [binary, firmware]) where !FileManager.default.fileExists(atPath: needed.path) {
            alert(cannot, fromCheckout ? String(localized: "\(needed.path) is missing. Build notvm first (see the README).")
                  : String(localized: "Part of notvm is missing. Download notvm again."))
            return false
        }
        guard mayStartSent(machine, unattended: unattended) else { return false }
        let machine = toStart(forgettingOutgrownSize(machine), safe: safe)
        // One for each encrypted disk the machine is given, the first disk's first: notvm reads them in that order.
        var passwords: [String] = []
        if machine.system != .macos {
            let second = machine.disposable == true ? nil : machine.secondDisk
            for (disk, isSecond) in [(machine.disk, false), (second, true)] {
                guard let disk, DiskPassword.isNeeded(disk) else { continue }
                guard let password = diskPassword(for: machine, unattended: unattended, second: isSecond)
                else { return false }
                guard DiskPassword.input([password]) != nil else {
                    // Another is asked for at the next start.
                    if isSecond { unopenedSecond.insert(machine.id) } else { unopened.insert(machine.id) }
                    if isSecond { toKeepSecond[machine.id] = nil } else { toKeep[machine.id] = nil }
                    alert(cannot, DiskPassword.unusable)
                    return false
                }
                passwords.append(password)
            }
            // A question may have been on screen for a while.
            guard processes[machine.id] == nil, !busy.contains(machine.id) else { return false }
        }
        // A file, not a pipe: the machine keeps running, and printing, if the app is closed.
        guard let output = openLog(of: machine.id) else {
            alert(cannot, cannotLog(machine.id))
            return false
        }
        let process = Process()
        let input = Self.machineInput()
        process.executableURL = program(for: machine)
        // Where relative paths among a machine's options are looked for.
        process.currentDirectoryURL = store.deletingLastPathComponent()
        do {
            try writeIdentity(of: machine)
        } catch {
            alert(cannot, String(localized: "Cannot write the machine’s hardware names: \(error.localizedDescription)"))
            return false
        }
        process.arguments = arguments(machine) + (passwords.isEmpty ? [] : ["--password-stdin"])
        forwarded[machine.id] = Set(machine.advanced.ports)
        process.environment = ProcessInfo.processInfo.environment.merging(Self.environment(for: machine)) { $1 }
        process.standardInput = input
        process.standardOutput = output
        process.standardError = output
        let id = machine.id
        process.terminationHandler = { [weak self] ended in
            let status = ended.terminationStatus
            Task { @MainActor in self?.ended(id, status: status) }
        }
        noteLaunch(of: machine)
        forced.remove(machine.id)
        forgottenSaid.remove(machine.id)
        stoppedWithError.remove(machine.id)
        saved[machine.id] = nil
        startedWithHelper[machine.id] = machine.helper == true && machine.hasNetwork
        do {
            try process.run()
            // First on its standard input, before anything that is typed into the console.
            if !passwords.isEmpty, let lines = DiskPassword.input(passwords) {
                try input.fileHandleForWriting.write(contentsOf: lines)
            }
        } catch {
            alert(cannot, error.localizedDescription)
            return false
        }
        Self.log.info("started a machine, process \(process.processIdentifier)")
        processes[id] = process
        inputs[id] = input
        running.insert(id)
        since[id] = .now
        markStarted(id)
        return true
    }

    /// The process of a machine started here has ended: it is off.
    func ended(_ id: UUID, status: Int32) {
        // The last of what it printed, while it still counts as running.
        readConsoles()
        let why = Self.reason(in: consoles[id] ?? "")
        Self.log.info("a machine ended with status \(status)")
        // Read before `refresh` forgets it.
        let soon = since[id].map { -$0.timeIntervalSinceNow < 60 } ?? false
        processes[id] = nil
        inputs[id] = nil
        noteTransferRun(id, status: status)
        refresh()
        sweepLateShots()
        stateRevision += 1
        // What this run was started with, before the record of it is settled.
        let asRun = runRecord(of: id)
        let cut = forced.remove(id) != nil
        let renderer = noteRenderer(id, status: status)
        let machine = machines.first { $0.id == id }
        let thrownAway = machine.map(isUntouchedTrial) ?? false
        let failed = !cut && status != 0
        if failed { stoppedWithError.insert(id) }
        // One that stopped with an error did not shut down, and is not started again.
        let restarting = failed ? restarts.removeValue(forKey: id) : nil
        if let machine { noteInstall(machine, status: status, cut: cut) }
        // Before a throwaway machine goes, and its console and log with it.
        let report = failed ? Self.crashReport(in: consoles[id] ?? "", folder: crashFolder) : nil
        let kept = failed && thrownAway ? machine.flatMap { keepForReport($0) } : nil
        if let machine, machine.isThrowaway { discard(machine) }
        if !thrownAway { settleLaunchRecord(of: id) }
        finishInstall(id)
        // A saved password that no longer opens the disk is asked for again, and says nothing of the saved state.
        let locked = failed && DiskPassword.isWrong(why)
        // notvm names the disk it could not open.
        if locked, (asRun ?? machine)?.secondDisk.map({ why?.contains($0 + ":") == true }) == true {
            unopenedSecond.insert(id)
        } else if locked {
            unopened.insert(id)
        }
        if status == 0 { opened(id) }
        (toKeep[id], toKeepSecond[id]) = (nil, nil)
        // One asked for just before the end, that nobody waited for.
        if let machine { discardLeftPictures(of: machine, run: asRun) }
        // Only a resume that failed leaves a saved state that other settings would fit.
        var resume = false
        if failed, !locked, !thrownAway, let machine, machine.disposable != true,
           FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk)) {
            resume = asLaunched(machine) != nil
        }
        let name = machine?.name ?? String(localized: "The machine")
        guard failed else {
            if renderer == .off { alert(String(localized: "3D acceleration is now off for “\(name)”"), Self.without3D) }
            return
        }
        let words = Self.stopped(name, why: why, report: report != nil, thrownAway: thrownAway, renderer: renderer)
        let said = restarting.map {
            words.message + " " + ($0.snapshot ? String(localized: "No snapshot was taken and it was not started again.")
                : String(localized: "It was not started again."))
        }
        let refused = thrownAway ? nil : machine.flatMap { RefusedSetting.of(why, in: asRun ?? $0) }
        if let refused {
            alert(String(localized: "Cannot start “\(name)”"), refused.message)
        } else {
            alert(words.title, said ?? words.message)
        }
        (crashReport, problemMachine, problemKept) = (report, id, kept)
        if resume { problemResume = id }
        problemSetting = refused
        // Not where it was one already, or has a saved state that it would lose.
        if soon, !locked, !thrownAway, let machine, asRun?.safeStart != true, machine.template != true,
           !FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk)) {
            problemSafeStart = id
        }
    }

    /// What a run did to the machine's 3D acceleration.
    enum Renderer {
        case fine, crashed
        /// It crashed while the machine was resuming from a saved state, which keeps 3D on.
        case keptBySavedState
        /// It crashed for the second time, and the machine goes on without it.
        case off
    }

    /// How often the 3D renderer may crash, one run after another, before a machine goes on without it.
    nonisolated static let rendererCrashesAllowed = 2

    nonisolated static var without3D: String {
        String(localized: "Its 3D graphics crashed twice, so it goes on without them. To try again, turn on “3D acceleration” on the machine’s page.")
    }

    /// Whether notvm said in the log of a run that the 3D renderer crashed: `renderer_crash.rs` has the line. The whole
    /// log is read, in pieces: with Vulkan the machine goes on after the crash, and may print any amount more. The system
    /// in the machine prints there too, and can turn off no more than its own 3D with it.
    nonisolated static func rendererCrashed(inLog log: URL) -> Bool {
        guard let file = openToRead(log) else { return false }
        defer { try? file.close() }
        let line = Data("\n[notvm] the 3D renderer crashed\n".utf8)
        // The end of what was read before, so that a line cut in two is found. The first line has a break before it too.
        var tail = Data("\n".utf8)
        while let piece = try? file.read(upToCount: 1 << 20), !piece.isEmpty {
            tail.append(piece)
            if tail.range(of: line) != nil { return true }
            tail = Data(tail.suffix(line.count - 1))
        }
        tail.append(contentsOf: "\n".utf8)
        return tail.range(of: line) != nil
    }

    /// A log, open for reading. A machine's process may write where its log is: a link in its place is not followed, nor
    /// a pipe waited for, and only a file is read.
    nonisolated static func openToRead(_ log: URL) -> FileHandle? {
        let descriptor = open(log.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard descriptor >= 0 else { return nil }
        let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        var found = stat()
        return fstat(descriptor, &found) == 0 && found.st_mode & S_IFMT == S_IFREG ? file : nil
    }

    /// Count a crash of the 3D renderer, and turn 3D acceleration off at the second in a row. A saved state was made
    /// with 3D and opens with nothing else, so while there is one the setting stays.
    private func noteRenderer(_ id: UUID, status: Int32) -> Renderer {
        guard var machine = machines.first(where: { $0.id == id }), machine.system != .windows, machine.graphics,
              machine.acceleration, runRecord(of: id)?.safeStart != true else { return .fine }
        let crashed = Self.rendererCrashed(inLog: log(of: id))
        let before = machine.rendererCrashes
        if crashed {
            machine.rendererCrashes = (before ?? 0) + 1
        } else if status == 0 {
            machine.rendererCrashes = nil
        }
        // notvm removes a saved state once it has resumed from it: one still there after an error did not get that far.
        let saved = FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk))
        let off = (machine.rendererCrashes ?? 0) >= Self.rendererCrashesAllowed && crashed && !saved
        if off { (machine.acceleration, machine.rendererCrashes) = (false, nil) }
        if off || machine.rendererCrashes != before { update(machine) }
        return off ? .off : !crashed ? .fine : saved && status != 0 ? .keptBySavedState : .crashed
    }

    /// What is said of a machine that stopped with an error, from the reason it gave and whether it left a report.
    nonisolated static func stopped(_ name: String, why: String?, report: Bool, thrownAway: Bool, renderer: Renderer = .fine)
        -> (title: String, message: String) {
        if renderer != .fine, !thrownAway {
            let said = switch renderer {
            case .off: without3D
            case .keptBySavedState:
                String(localized: "Its 3D graphics crashed while it was resuming. To start it afresh, use Discard Saved State on the machine’s page.")
            default: String(localized: "Its 3D graphics crashed. Start it again. If they crash once more, it goes on without them.")
            }
            return (String(localized: "“\(name)” stopped unexpectedly"), said)
        }
        let title = report ? String(localized: "“\(name)” stopped unexpectedly")
            : String(localized: "“\(name)” stopped with an error")
        let message = if report {
            thrownAway ? String(localized: "It was thrown away. The crash report says why it stopped.")
                : String(localized: "Start it again. If it keeps happening, the crash report says why.")
        } else if thrownAway {
            why.map { String(localized: "It was thrown away. \($0)") } ?? String(localized: "It was thrown away.")
        } else {
            why ?? String(localized: "The Console tab on its page says why.")
        }
        return (title, message)
    }

    /// A program's complaint as a sentence of the app's: without the tag it is printed with, with a capital and a full
    /// stop.
    nonisolated static func sentence(_ complaint: String) -> String {
        var words = complaint.trimmingCharacters(in: .whitespacesAndNewlines)
        if words.hasPrefix("notvm: ") { words.removeFirst("notvm: ".count) }
        guard let first = words.first, let last = words.last else { return words }
        return first.uppercased() + words.dropFirst() + (".!?…".contains(last) ? "" : ".")
    }

    /// Where notvm writes what it knows of a crash.
    nonisolated static let crashReports = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Library/Logs/notvm")

    /// The crash report a machine's own notvm wrote, from the line it printed on its console: reports are named
    /// after the disk, which another machine's can share. Only a file among the reports that is there counts, as the
    /// system in the machine prints on the same console.
    nonisolated static func crashReport(in console: String, folder: URL = crashReports) -> URL? {
        let notice = "[notvm] a crash report is in "
        guard let line = console.split(whereSeparator: \.isNewline).last(where: { $0.hasPrefix(notice) }) else {
            return nil
        }
        let report = URL(fileURLWithPath: String(line.dropFirst(notice.count))).standardizedFileURL
        guard report.deletingLastPathComponent().path == folder.standardizedFileURL.path,
              report.pathExtension == "txt",
              FileManager.default.fileExists(atPath: report.path) else { return nil }
        return report
    }

    /// What notvm last said of its own trouble, in the app's words where it names an option.
    static func reason(in console: String) -> String? {
        guard let line = console.split(whereSeparator: \.isNewline).last(where: { $0.hasPrefix("notvm: ") }) else {
            return nil
        }
        return sentence(line.dropFirst("notvm: ".count)
            .replacingOccurrences(of: "--discard-state starts it afresh and loses what was not saved", with: String(localized: """
                Discard Saved State on the machine’s page starts it afresh, and what was not saved is lost
                """))
            .replacingOccurrences(of: "--discard-state starts the machine afresh",
                                  with: String(localized: "To start afresh, use Discard Saved State on the machine’s page"))
            .replacingOccurrences(of: """
                copy the disk out of it into one of notvm's with `notvm img import <image> <new disk.img>`, and start \
                from that copy
                """, with: String(localized: """
                remove this machine from the list, then drop the file on notvm, which makes a new one with a copy of it
                """)))
    }
}
