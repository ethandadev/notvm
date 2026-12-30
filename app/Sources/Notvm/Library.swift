import Foundation
@preconcurrency import UserNotifications
import Observation
import os
import SwiftUI

/// The list of machines and the ones that are running.
@MainActor
@Observable
final class Library {
    var machines: [Machine] = []
    /// What each machine last printed.
    private(set) var consoles: [UUID: String] = [:]
    var running: Set<UUID> = []
    /// What each running machine says of itself, and what it is using.
    private(set) var statuses: [UUID: Control.Status] = [:]
    /// Whether each running machine was last told that the Mac is under pressure (hot, or in Low Power Mode).
    @ObservationIgnored var told: [UUID: Bool] = [:]
    /// The ports each running machine has been asked to forward.
    var forwarded: [UUID: Set<String>] = [:]
    private(set) var usage: [UUID: Usage] = [:]
    /// The latest of those, a second apart, for the graphs.
    private(set) var history: [UUID: [Usage]] = [:]
    nonisolated static let historyLength = 60
    /// When the app first saw each running machine.
    var since: [UUID: Date] = [:]
    /// The volumes being set.
    let volumes = Volumes()
    /// How long the running machines have been on.
    let use = UseTimes()
    /// The room left for the running machines' disks.
    let room = RoomWatcher()
    /// Brings up the Storage window, for a notification's button.
    @ObservationIgnored var showStorage: (() -> Void)?
    /// The last picture of each machine's screen.
    private(set) var pictures: [UUID: NSImage] = [:]
    /// The snapshots of each machine's disk, and the machines whose disk is being copied.
    private(set) var snapshots: [UUID: [String]] = [:]
    /// What each of them takes of the disk's room, where that can be told.
    private(set) var snapshotSizes: [UUID: [String: Int64]] = [:]
    /// The small picture kept with each snapshot, where there is one.
    private(set) var snapshotPictures: [UUID: [String: NSImage]] = [:]
    /// What is being done to a machine's disk, by machine, as its page says it.
    var activity: [UUID: String] = [:]
    /// The machines whose disks are being worked on, which are not to be touched meanwhile.
    var busy: Set<UUID> { Set(activity.keys) }
    /// What takes a while and has no machine's page to say it on yet, such as opening an exported machine.
    var working: [String] = []
    var problem: String? {
        didSet {
            // A heading and a report go with the message they were set after, never with one that replaces it.
            (problemTitle, crashReport) = (nil, nil)
            // What was kept of a thrown-away machine goes with a message that is replaced. One dismissed may be on its
            // way to the report, which clears up after itself.
            if problem != nil { discardKept(problemKept) }
            (problemMachine, problemKept, problemResume, problemEject) = (nil, nil, nil, nil)
            (problemSafeStart, problemSetting) = (nil, nil)
            guard let problem else { return }
            problemsRaised += 1
            // Read with: log show --predicate 'subsystem == "dev.ethanda.notvm"' --info --last 1d
            // The words can hold file names, which the system keeps out of the log unless it is asked for them.
            Self.log.error("\(problem, privacy: .private)")
            showMainWindow?()
        }
    }
    /// How many problems there have been, so that one raised by a call can be told from one that was there before it.
    @ObservationIgnored private(set) var problemsRaised = 0
    /// What `problem` is about, as its alert's heading says it. Set it after `problem`, which clears it.
    var problemTitle: String?
    /// The report notvm wrote when the machine of `problem` crashed, to show in the Finder. Set it after `problem`,
    /// which clears it.
    var crashReport: URL?
    /// The machine of `problem`, when it stopped with an error, so that it can be reported; and for one that was thrown
    /// away, what was kept of it for that. Set them after `problem`, which clears them.
    var problemMachine: UUID?
    var problemKept: URL?
    /// The machine of `problem` when it could not carry on from its saved state with the settings it has now, so that
    /// the ones it was suspended with can be offered. Set it after `problem`, which clears it.
    var problemResume: UUID?
    /// The machine of `problem` when it has no room for another USB stick, so that ejecting them can be offered. Set it
    /// after `problem`, which clears it.
    var problemEject: UUID?
    /// The machine of `problem` when it stopped soon after its start, so that a safe start can be offered. Set it after
    /// `problem`, which clears it.
    var problemSafeStart: UUID?
    /// The setting that kept the machine of `problem` from starting, where that is known. Set it after `problem`, which
    /// clears it.
    var problemSetting: RefusedSetting?
    /// The machines whose last run ended with an error.
    @ObservationIgnored var stoppedWithError: Set<UUID> = []
    /// The machines being shut down to be started again.
    var restarts: [UUID: Restart] = [:]
    /// The restart being asked about.
    var restartAsked: Restart.Request?
    /// The machine whose ssh is to be set up, as a menu asks its page to.
    var sshAsked: UUID?
    /// The machine whose screen floats in the small window, and what opens and closes that window; tests do neither.
    var floating: UUID?
    @ObservationIgnored var showFloating: (Library) -> Void = { FloatingPanel.show($0) }
    @ObservationIgnored var hideFloating: () -> Void = { FloatingPanel.hide() }
    /// The large preview, while it is up.
    var previewing: Preview?
    @ObservationIgnored weak var keyboardWasAt: NSResponder?
    /// The machines that may hold a USB stick of files, as far as this run of the app knows.
    var sticksMayBeIn: Set<UUID> = []
    /// The notices that offer to eject a machine's sticks, which go when the sticks do.
    @ObservationIgnored var stickNotices: [UUID: [UUID]] = [:]
    static let log = Logger(subsystem: "dev.ethanda.notvm", category: "library")
    /// Whether the main window is on the screen, for what is said only there; tests say.
    @ObservationIgnored var mainWindowShown: @MainActor () -> Bool = {
        NSApp?.windows.contains { window in
            window.identifier?.rawValue.hasPrefix("main") == true && window.isVisible
                && window.occlusionState.contains(.visible)
        } ?? false
    }
    /// Brings the main window back, which is where problems and questions are shown.
    @ObservationIgnored var showMainWindow: (() -> Void)?
    /// The system the welcome was told, for the form that makes a machine.
    var preferredSystem: Machine.System = .linux
    /// The installer the welcome was told, by its id, for the form that makes a machine. Kept only until that form has
    /// read it, so that a later New Machine starts plain.
    var preferredInstaller: String?
    /// Whether the welcome is shown on the main window. Kept here, rather than sent as a one-off message, so that a
    /// request made while the window is still being opened is there for it when it appears.
    var welcoming = false

    /// What the window shows, and the sheets and questions that menus open.
    var page: Page? {
        didSet {
            UserDefaults.app.set(page?.stored, forKey: Settings.page)
            // What was gone to is not left behind a preview.
            if page != oldValue { closePreview() }
        }
    }
    var adding = false
    var creating = false
    /// An installer image opened from outside, for the form that makes a machine, or the welcome, to take.
    var openedImage: URL?
    /// The report sheet, while it is open.
    var reporting: ReportRequest?
    var removing: Machine?
    /// The machine last taken off the list with its disk kept, for Edit > Put Back Removed Machine, which is there
    /// after the notice that offers it has gone.
    var lastRemoved: RemovedMachine?
    var stopping: UUID?
    var showingPalette = false
    /// What is typed in the sidebar's search field. The overview filters its machines by it too.
    var machineQuery = ""
    /// An installer image dropped on the window, waiting to be told what to do with it.
    var trying: URL?
    /// How many times running each throwaway machine has not been found.
    @ObservationIgnored private var gone: [UUID: Int] = [:]

    var selected: Machine? {
        guard case .machine(let id) = page else { return nil }
        return machines.first { $0.id == id }
    }

    var processes: [UUID: Process] = [:]
    /// Which machines are already running is only known after this.
    @ObservationIgnored private var firstLook: Task<Void, Never>?
    /// Wait until the machines that were running when the app opened are known.
    func looked() async { await firstLook?.value }

    /// Whether this run of the app has a program of the machine's that it has not seen end.
    func isStartedHere(_ id: UUID) -> Bool { processes[id] != nil }

    /// Machines whose power was cut on purpose, which is not an error.
    @ObservationIgnored var forced: Set<UUID> = []
    /// Whether each machine this run of the app started was given the helper's server.
    @ObservationIgnored var startedWithHelper: [UUID: Bool] = [:]
    /// The machines whose own window was asked to stay above the other windows.
    var onTop: Set<UUID> = []
    /// The running machines whose engine is known to have no Live Screen.
    var withoutLiveScreen: Set<UUID> = []
    /// What has been said of each running machine's 3D.
    @ObservationIgnored var graphicsTrouble: [UUID: GraphicsTrouble] = [:]
    /// Raised when something on disk that the views show has changed.
    var stateRevision = 0
    var inputs: [UUID: Pipe] = [:]
    private var timer: Timer?
    /// Whether the list is brought up to date every second. Not in the tests, which say themselves who answers: a test
    /// held up for ten seconds would otherwise find its throwaway machine, which never ran, already swept away.
    @ObservationIgnored var refreshesItself = !TestRun.isOne
    private var meter = Meter()
    /// The memory each running machine last said it takes, and its process. It stands until the next answer: one that is
    /// late, and macOS's own number in its place, would be a peak that is not there.
    private var saidMemory: [UUID: (pid: Int32, bytes: UInt64)] = [:]
    /// Kept here, not in the view, so that a download goes on being shown when the page is left and come back to.
    @ObservationIgnored let downloads = Downloads()
    /// Views showing a picture: while there are any, pictures of the running machines are taken.
    private var watchers = 0
    private var picturing = false
    /// Each machine's log as it was when its console was last read, and how many reads there have been, for tests.
    @ObservationIgnored private var consoleLooks: [UUID: ConsoleLook] = [:]
    @ObservationIgnored private(set) var consoleReads = 0
    /// The picture last read from each machine's file, and what the file held.
    @ObservationIgnored private var readPictures: [UUID: (file: Data, picture: NSImage)] = [:]
    private var ticks = 0
    /// Holds the Mac awake while machines run, if asked for.
    private var awake: NSObjectProtocol?

    /// The checkout of notvm that holds the binary and the firmware.
    let root: URL
    let store: URL
    /// The library: the folder of the list of machines, and of what the app keeps about each.
    var folder: URL { store.deletingLastPathComponent() }
    /// Where the machines' logs go: the library when NOTVM_LIBRARY is set, ~/Library/Logs/notvm/machines otherwise.
    /// Tests give it a folder of their own.
    @ObservationIgnored var machineLogs: URL
    /// Where notvm writes its crash reports; tests give it another.
    @ObservationIgnored var crashFolder = Library.crashReports
    /// Tests give a program of their own, which stands in for `notvm`.
    @ObservationIgnored var binaryOverride: URL?
    /// How a file is put in the Trash; tests keep theirs out of the user's.
    @ObservationIgnored var moveToTrash: (URL) throws -> Void = {
        try FileManager.default.trashItem(at: $0, resultingItemURL: nil)
    }
    /// Asks whether a machine that was sent to another Mac is to start here too; tests answer for themselves.
    @ObservationIgnored var confirmSentStart: @MainActor (String) -> Bool = { words in
        NSApp?.activate()
        return Library.sentStartQuestion(words).runModal() == .alertSecondButtonReturn
    }
    @ObservationIgnored var diskSecrets = DiskSecrets()
    /// Machines whose saved password did not open the disk. It stays saved, as an older copy of the disk may need it.
    @ObservationIgnored var unopened: Set<UUID> = []
    /// The files of pictures that may yet be written, by the machine that was asked for them.
    @ObservationIgnored var lateShots: [UUID: Set<URL>] = [:]
    /// The same of second disks, which have passwords of their own.
    @ObservationIgnored var unopenedSecond: Set<UUID> = []
    /// Typed passwords to be kept once they have opened their disk.
    @ObservationIgnored var toKeep: [UUID: String] = [:]
    /// The same for second disks.
    @ObservationIgnored var toKeepSecond: [UUID: String] = [:]
    /// The machines of whose fingerprints, forgotten in this run, something has been said.
    @ObservationIgnored var forgottenSaid: Set<UUID> = []
    /// The password just typed for a new machine, while it is started for the first time.
    @ObservationIgnored var passwordInHand: [UUID: String] = [:]
    /// Starts a machine the app has just made, and says whether it is running; tests start nothing.
    @ObservationIgnored var launch: @MainActor (Library, Machine) -> Bool = {
        $0.start($1)
        return $0.running.contains($1.id)
    }
    /// The list on disk could be neither read nor set aside, so saving would write over it.
    private var listIsKept = false
    /// Set for pictures of the app, whose machines are made up: none is asked how it is, and no tool is run.
    @ObservationIgnored var stillLife = false
    /// Set for pictures of the app: what the page or palette that owns it opens with.
    @ObservationIgnored var asked: Asked?
    /// What a posed machine says its address is, by its disk.
    @ObservationIgnored fileprivate(set) var posedAddresses: [UUID: String] = [:]

    /// What a page is asked or told inside itself, where nothing outside it can set it.
    enum Asked: Equatable {
        case discardSavedState
        case restore(String)
        case delete(String)
        case rename(String)
        case grow(gigabytes: Int)
        /// Every name of a machine's hardware, shown.
        case names
        /// Words already typed into the command palette.
        case palette(String)
        /// An encrypted disk for a new machine, with this typed as its password, twice.
        case encrypting(String, again: String)
        /// The account of an installer that sets itself up, with what is typed.
        case account(name: String, user: String, password: String, again: String)
    }

    init() {
        let environment = ProcessInfo.processInfo.environment
        let configured = environment["NOTVM_ROOT"] ?? Bundle.main.object(forInfoDictionaryKey: "NotvmRoot") as? String
        root = URL(fileURLWithPath: configured ?? FileManager.default.currentDirectoryPath)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let directory = environment["NOTVM_LIBRARY"].map { URL(fileURLWithPath: $0) }
            ?? support.appendingPathComponent("notvm")
        Self.prepare(directory, tighten: environment["NOTVM_LIBRARY"] == nil)
        store = directory.appendingPathComponent("machines.json")
        machineLogs = environment["NOTVM_LIBRARY"] == nil ? Support.logsFolder.appendingPathComponent("machines") : directory
        load()
        for machine in machines { _ = forgettingOutgrownSize(machine) }
        // Pictures a notice was showing when the app was quit, or that were being shared.
        try? FileManager.default.removeItem(at: shots)
        Self.discardPassingPictures(in: directory)
        for machine in machines {
            // One of an encrypted machine was left by an app that quit or crashed while it was being taken.
            discardLeftPictures(of: machine)
            pictures[machine.id] = NSImage(contentsOf: picture(of: machine.id))
        }
        firstLook = Task {
            await poll()
            noteRunningAtLaunch()
            discardCopiedPictures(keeping: running)
            for machine in machines where machine.startWithApp == true && !running.contains(machine.id) {
                start(machine, unattended: true)
            }
            startWhatWasRunning()
        }
        let timer = Timer(timeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.refreshesItself else { return }
                self.refresh()
                self.sweepLateShots()
            }
        }
        // In every mode: while the app waits for machines to stop before quitting, the run loop is not in the usual one.
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    /// Delete the pictures of screens that are only there while they are being copied, saved or read. An app that quit
    /// or crashed just then, or a machine that answered too late, left one, and it may be of an encrypted machine.
    private nonisolated static func discardPassingPictures(in folder: URL) {
        let files = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        for file in files {
            let name = file.lastPathComponent
            // Named after the machine: a file of the person's own is left alone.
            guard [".text.png", ".clip.png", ".shot.png"].contains(where: name.hasSuffix),
                  UUID(uuidString: String(name.prefix(36))) != nil else { continue }
            try? FileManager.default.removeItem(at: file)
        }
    }

    /// Make the library folder for the person alone: it holds disks, pictures of screens and captures of traffic. One
    /// that is already there is left as it is, unless it is the app's own (`tighten`), which an earlier version made
    /// readable by others.
    nonisolated static func prepare(_ folder: URL, tighten: Bool) {
        var found = stat()
        if lstat(folder.path, &found) == 0 {
            if tighten, found.st_mode & S_IFMT == S_IFDIR, found.st_uid == getuid(), found.st_mode & 0o077 != 0 {
                chmod(folder.path, 0o700)
            }
            return
        }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true,
                                                 attributes: [.posixPermissions: 0o700])
    }

    private func load() {
        do {
            let data = try Data(contentsOf: store)
            do {
                let entries = try JSONDecoder().decode([ListEntry].self, from: data)
                // An earlier version left the mark on machines that were kept.
                machines = entries.compactMap(\.machine).map { Self.keptIfKept($0) }
                if machines.count < entries.count { keepUnreadable(data, lost: entries.count - machines.count) }
            } catch {
                setListAside()
            }
        } catch CocoaError.fileReadNoSuchFile where FileManager.default.fileExists(atPath: folder.path) {
            findMachines()
        } catch CocoaError.fileReadNoSuchFile {
            // The folder is a link to a drive that is not there, or could not be made. The list on that drive may come
            // back while the app is open, and an empty one is not to be written over it.
            listIsKept = true
            problem = String(localized: """
                The library folder \(folder.path) cannot be found. If it is on another drive, connect the drive and open \
                notvm again. Changes will not be saved until then.
                """)
        } catch {
            listIsKept = true
            problem = String(localized: """
                Could not read the list of machines at \(store.path): \(error.localizedDescription) \
                Changes will not be saved until notvm can read it. Check the file’s permissions, then \
                open notvm again.
                """)
        }
    }

    /// One entry of the list, which may be one this version cannot read, such as a kind of system it does not know.
    private struct ListEntry: Decodable {
        let machine: Machine?
        init(from decoder: Decoder) { machine = try? Machine(from: decoder) }
    }

    /// Where a copy of a list that could not all be read goes.
    private var unreadableCopy: URL {
        folder.appendingPathComponent("machines-unreadable-\(Int(Date().timeIntervalSince1970)).json")
    }

    /// Some entries could not be read. The file as it is gets a copy of its own before anything is saved over it.
    private func keepUnreadable(_ data: Data, lost: Int) {
        let copy = unreadableCopy
        do {
            try data.write(to: copy, options: .withoutOverwriting)
        } catch {
            listIsKept = true
            problem = String(localized: """
                Part of the list of machines at \(store.path) could not be read, and a copy of it could not be made: \
                \(error.localizedDescription) Changes will not be saved.
                """)
            return
        }
        save()
        problem = lost == 1
            ? String(localized: "One machine could not be read. The rest are here, and the old list is at \(copy.path).")
            : String(localized: "\(lost) machines could not be read. The rest are here, and the old list is at \(copy.path).")
    }

    /// Move a list that makes no sense out of the way, so that it can be repaired, and start an empty one.
    private func setListAside() {
        let copy = unreadableCopy
        do {
            try FileManager.default.moveItem(at: store, to: copy)
        } catch {
            listIsKept = true
            problem = String(localized: """
                The list of machines at \(store.path) is damaged and could not be moved aside: \
                \(error.localizedDescription) Changes will not be saved.
                """)
            return
        }
        save()
        problem = String(localized: """
            The list of machines was damaged, so notvm started a new one. The old list is at \
            \(copy.path). Your disks are untouched: add them again with File ▸ Use an Existing Disk.
            """)
    }

    /// On the first run: the disks the scripts in the checkout make.
    private func findMachines() {
        let found: [(String, Machine.System, String)] = [
            ("Windows 11", .windows, "artifacts/win11.img"),
            ("Arch Linux", .linux, "artifacts/arch-uefi.img"),
        ]
        machines = found.compactMap { name, system, path in
            let disk = root.appendingPathComponent(path).path
            return FileManager.default.fileExists(atPath: disk) ? Machine(name: name, system: system, disk: disk) : nil
        }
        save()
    }

    func save() {
        guard !listIsKept else { return }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        do {
            let data = try encoder.encode(machines)
            // The list as it was is kept beside the new one, in case this one is not what was meant.
            if let old = try? Data(contentsOf: store), old != data {
                try? old.write(to: folder.appendingPathComponent("machines.json.bak"), options: .atomic)
            }
            try data.write(to: store, options: .atomic)
        } catch {
            problem = String(localized: "Could not save the list of machines: \(error.localizedDescription)")
        }
    }

    /// The page that was showing when the app last quit, if it is still there; otherwise the first machine.
    var lastPage: Page? {
        let kept = UserDefaults.app.string(forKey: Settings.page).flatMap(Page.init(stored:))
        if case .machine(let id) = kept, !machines.contains(where: { $0.id == id }) {
            return machines.first.map { .machine($0.id) }
        }
        return kept ?? machines.first.map { .machine($0.id) }
    }

    func update(_ machine: Machine) {
        guard let index = machines.firstIndex(where: { $0.id == machine.id }), machines[index] != machine else { return }
        if machines[index].secondDisk != machine.secondDisk { forgetSecondPassword(of: machines[index]) }
        machines[index] = Self.keptIfKept(machine, before: machines[index])
        save()
    }

    /// `machine` without the mark of one made to be thrown away, unless it is that still and was (`before`) all along.
    /// Once kept, it is to stay so: with the mark left on, discarding the changes of one run would delete its disk.
    nonisolated static func keptIfKept(_ machine: Machine, before: Machine? = nil) -> Machine {
        guard machine.throwaway != nil, !machine.isThrowaway || before.map({ !$0.isThrowaway }) ?? false else { return machine }
        var kept = machine
        kept.throwaway = nil
        return kept
    }

    @discardableResult
    func add(disk: URL) -> UUID? {
        if let listed = machines.first(where: { $0.disk == disk.path }) { return listed.id }
        // A machine writes over its disk, so only what is plainly a raw disk image is taken for one.
        guard Self.diskEndings.contains(disk.pathExtension.lowercased()), !Self.isPacked(disk) else {
            problem = String(localized: """
                \(disk.lastPathComponent) is not a disk notvm can use. It takes .img, .raw, .ndisk and .nenc files, and \
                copies qcow2, VMDK, VDI, VHD and VHDX disks into one of its own.
                """)
            return nil
        }
        // The person's own name for the file, and so the machine's.
        let name = disk.deletingPathExtension().lastPathComponent
        let system = Machine.System.guess(from: name)
        let machine = Machine(name: unusedName(name), system: system, disk: disk.path)
        machines.append(machine)
        save()
        return machine.id
    }

    /// `base`, or with the first number that no machine's name has yet.
    func unusedName(_ base: String) -> String {
        MachineNaming.defaultName(base: base, existing: machines.map(\.name))
    }

    /// List a machine that was taken off again, exactly as it was and under the same number, at `index` (or the end if
    /// the list is shorter now). The number matters: ssh keys the machine's host key by it. Not when its number or its
    /// disk is listed already. What `remove` deleted of it (its screen picture, traffic capture, hardware names, launch
    /// record and logs) is not brought back; the app makes each of those again when the machine next runs.
    @discardableResult
    func reinsert(_ machine: Machine, at index: Int) -> Bool {
        guard !machines.contains(where: { $0.id == machine.id || $0.disk == machine.disk }) else { return false }
        machines.insert(Self.keptIfKept(machine), at: max(0, min(index, machines.count)))
        save()
        return true
    }

    /// The installer the welcome chose, which only the first form after it is given.
    func takePreferredInstaller() -> String? {
        defer { preferredInstaller = nil }
        return preferredInstaller
    }

    /// What the volume under a folder is like; tests answer for it.
    @ObservationIgnored var volumeHolding: @MainActor (URL) -> DiskVolume = { DiskVolume.holding($0) }

    /// How a disk is made as long as it is to be; tests answer for it.
    @ObservationIgnored var lengthenDisk: @Sendable (URL, UInt64, Bool) throws -> Void = {
        try DiskVolume.lengthen($0, to: $1, sparse: $2)
    }

    /// The disks that take their whole size at once and are still being made.
    @ObservationIgnored var making: [UUID: Task<Bool, Never>] = [:]

    /// The machines whose screen's text is being copied.
    @ObservationIgnored var readingScreens: Set<UUID> = []

    /// The disks being made longer away from the main thread, and how long each is to be.
    @ObservationIgnored var coming: [String: UInt64] = [:]

    /// The names given out by `freeDataDisk`, whose files may still be being made: two at once must not get one name, as
    /// the one that fails takes its files away again.
    @ObservationIgnored var promised: Set<String> = []

    /// Run `notvm snapshot`, which knows what belongs to a machine: its disk, UEFI variables and TPM.
    func snapshotTool(_ arguments: [String], quietly: ((String) -> Void)? = nil) async -> String? {
        await tool(["snapshot"] + arguments, quietly: quietly)
    }

    /// Run the notvm command line with `arguments`, away from the main thread. What it prints, or nil (and the
    /// problem shown) when it fails.
    func tool(_ arguments: [String], quietly: ((String) -> Void)? = nil) async -> String? {
        await run(binary, arguments, quietly: quietly)
    }

    /// Run `program` with `arguments`, away from the main thread. What it prints, or nil when it fails, with why given to
    /// `quietly`, or shown as the problem when there is none.
    func run(_ binary: URL, _ arguments: [String], quietly: ((String) -> Void)? = nil) async -> String? {
        func fail(_ why: String) {
            if let quietly { quietly(why) } else { problem = why }
        }
        guard let (status, out, err) = await Self.execute(binary, arguments) else {
            fail(fromCheckout ? String(localized: "Could not run \(binary.path). Build notvm first (see the README).")
                : String(localized: "Part of notvm is missing. Download notvm again."))
            return nil
        }
        if status != 0 {
            let said = err.trimmingCharacters(in: .whitespacesAndNewlines)
            fail(said.hasPrefix("notvm: ") ? Self.sentence(said) : said)
            return nil
        }
        return out
    }

    /// What is plugged into the Mac's USB ports, for handing to a machine.
    func usbDevices() async -> [USBDevice] {
        guard !stillLife else { return [] }
        let binary = binary
        return await Task.detached {
            let process = Process()
            let output = Pipe()
            process.executableURL = binary
            process.arguments = ["--usb", "list"]
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            guard (try? process.run()) != nil else { return [] }
            let out = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            return USBDevice.list(from: String(decoding: out, as: UTF8.self))
        }.value
    }

    func loadSnapshots(_ machine: Machine, quietly: ((String) -> Void)? = nil) async {
        guard !stillLife else { return }
        // The disk of a running machine is locked, and the list does not need it.
        let list = await snapshotTool([machine.disk, "list"], quietly: quietly)
        // Not known, rather than none, when they cannot be read. The tool lists nothing, and does not fail, for a disk
        // that is not there, as on a drive that is unplugged.
        guard let list, !list.isEmpty || FileManager.default.fileExists(atPath: machine.disk) else {
            snapshots[machine.id] = nil
            return
        }
        // A note follows its name after a tab.
        let names = list.split(separator: "\n").map { String($0.prefix { $0 != "\t" }) }
        snapshots[machine.id] = names
        let disk = machine.disk
        snapshotSizes[machine.id] = names.reduce(into: [:]) { sizes, name in
            sizes[name] = Self.snapshotSize(of: disk, named: name)
        }
        snapshotPictures[machine.id] = names.reduce(into: [:]) { pictures, name in
            pictures[name] = SnapshotPictures.image(disk: disk, name: name)
        }
    }

    /// `verb` is `save`, `restore` or `delete`. Says whether it was done.
    @discardableResult
    func snapshot(_ verb: String, _ name: String, of machine: Machine) async -> Bool {
        guard !running.contains(machine.id), activity[machine.id] == nil else { return false }
        activity[machine.id] = switch verb {
        case "restore": String(localized: "Restoring snapshot…")
        case "delete": String(localized: "Deleting snapshot…")
        default: String(localized: "Taking snapshot…")
        }
        // What is about to be thrown away is kept first, as one of the app's own snapshots, unless that is turned off.
        if verb == "restore", AutoSnapshots.beforeRisk, !(await autoSnapshot(machine, .restore, keeping: name)) {
            activity[machine.id] = nil
            return false
        }
        var flags: [String] = []
        if verb == "restore" {
            // The command line keeps what is there, unless that was just done above. A suspended machine's memory it
            // discards only when told: the question that was answered said so.
            if AutoSnapshots.beforeRisk, machine.hasControls, !stillLife { flags.append("--discard-current") }
            if isSuspended(machine) { flags.append("--discard-state") }
        }
        let done = await snapshotTool([machine.disk, verb, name] + flags)
        if done != nil, verb == "save" {
            keepPicture(for: machine, with: name)
            scheduledFailures[machine.id] = nil
        }
        if done != nil, verb == "delete" { SnapshotPictures.remove(disk: machine.disk, name: name) }
        if done != nil, verb == "restore" { lowerGrownSize(of: machine) }
        await loadSnapshots(machine)
        activity[machine.id] = nil
        return done != nil
    }

    /// A second machine with a copy of this one's disk. On APFS the copy takes no time and no space at first. A second
    /// disk that the library keeps is copied too; one from elsewhere is left out, as it could be any size and on any
    /// drive. When anything cannot be copied, nothing that was made is left and nothing is listed.
    func duplicate(_ machine: Machine) async -> UUID? {
        guard !running.contains(machine.id), activity[machine.id] == nil else { return nil }
        activity[machine.id] = String(localized: "Duplicating…")
        defer { activity[machine.id] = nil }
        var twin = machine
        twin.id = UUID()
        twin.use = nil
        // A machine made from a template is a machine of its own, numbered after the template.
        if machine.template == true {
            twin.template = nil
            twin.startWithApp = nil
            twin.name = unusedName(machine.name)
        } else {
            twin.name = unusedName(String(localized: "\(machine.name) copy"))
        }
        // A copy is made to be kept.
        if twin.isThrowaway { twin.disposable = nil }
        twin.throwaway = nil
        // The crashes were the first one's.
        twin.rendererCrashes = nil
        twin.secondDisk = nil
        // The kind of a disk is told by its name, so the copy keeps the ending.
        let kind = Self.copiedEnding(of: machine.disk)
        twin.disk = disks.appendingPathComponent("\(twin.id.uuidString).\(kind)").path
        try? FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)

        /// What this call may make, which is all that a failure takes away again.
        var made: [String] = []
        func claim(_ disk: String) {
            made += ([""] + Self.besideDisk).map { disk + $0 }.filter { !Self.exists(URL(fileURLWithPath: $0)) }
        }
        func undo() {
            for path in made { try? FileManager.default.removeItem(atPath: path) }
        }
        claim(twin.disk)
        guard await copyDisk(machine.disk, to: twin.disk, of: machine.system) else {
            undo()
            return nil
        }
        if let second = machine.secondDisk, FileManager.default.fileExists(atPath: second), isInDisks(second) {
            let copy = freeDataDisk(for: twin.name, ending: URL(fileURLWithPath: second).pathExtension).path
            claim(copy)
            guard await copyDisk(second, to: copy, of: machine.system) else {
                undo()
                return nil
            }
            twin.secondDisk = copy
        }
        // What the setup screen of the machine was told goes with it, which `notvm snapshot` does not know of.
        let setup = machine.disk + ".setup"
        if machine.system != .macos, FileManager.default.fileExists(atPath: setup) {
            let copy = twin.disk + ".setup"
            do {
                try await offTheCooperativePool {
                    try FileManager.default.copyItem(atPath: setup, toPath: copy)
                    try putOnTheDrive(copy)
                    try putOnTheDrive((copy as NSString).deletingLastPathComponent)
                }
            } catch {
                problem = error.localizedDescription
                undo()
                return nil
            }
        }
        machines.append(twin)
        save()
        return twin.id
    }

    /// Copy a disk and what belongs to it to `to`, where there is nothing yet. False, with the problem said, if not.
    private func copyDisk(_ from: String, to: String, of system: Machine.System) async -> Bool {
        let macos = system == .macos
        if !macos, await snapshotTool([from, "duplicate", to]) == nil { return false }
        let kept = [".nvram", ".tpm", ".identity", ".fingerprint"] + Self.macFiles
        do {
            try await offTheCooperativePool {
                // Copies on an APFS volume share their room until one is written to.
                if macos {
                    for suffix in [""] + Self.macFiles where FileManager.default.fileExists(atPath: from + suffix) {
                        try FileManager.default.copyItem(atPath: from + suffix, toPath: to + suffix)
                    }
                }
                // The machine is listed once this returns, so what it is listed with has to outlast a loss of power:
                // what is in each file, and then their names.
                for suffix in [""] + kept where FileManager.default.fileExists(atPath: to + suffix) {
                    try putOnTheDrive(to + suffix)
                }
                try putOnTheDrive((to as NSString).deletingLastPathComponent)
            }
        } catch {
            problem = error.localizedDescription
            return false
        }
        return true
    }

    /// Take a machine off the list. Its disk stays where it is, unless the app made it and `trash` is asked for.
    func remove(_ id: UUID, trash: Bool = false) {
        // Not while its disk is being copied or restored, which would put the disk back.
        guard !running.contains(id), !busy.contains(id), let machine = machines.first(where: { $0.id == id }) else {
            return
        }
        // One that is too busy to answer is not counted as running, and holds its disk all the same.
        guard !(trash && owns(machine) && Self.inUse(machine.disk)) else {
            problem = String(localized: "The disk of “\(machine.name)” is in use, so it was not moved to the Trash. Shut the machine down first.")
            return
        }
        // Asked before anything goes, while the machine is still listed.
        let second = trash && trashesSecondDisk(of: machine) ? machine.secondDisk : nil
        if trash && owns(machine) {
            do {
                // The disk, and what is kept beside it.
                if FileManager.default.fileExists(atPath: machine.disk) {
                    try moveToTrash(URL(fileURLWithPath: machine.disk))
                }
            } catch {
                problem = String(localized: "Could not move the disk to the Trash: \(error.localizedDescription)")
                return
            }
        }
        if trash && owns(machine) {
            // With the disk gone, what was kept beside it follows. One that will not go is no reason to stay listed.
            for suffix in Self.besideDisk {
                try? moveToTrash(URL(fileURLWithPath: machine.disk + suffix))
            }
            // And the fingerprint files that could not be read, which notvm put aside, numbered from the second on.
            let disk = URL(fileURLWithPath: machine.disk)
            let folder = disk.deletingLastPathComponent()
            let aside = disk.lastPathComponent + ".fingerprint.unreadable"
            for name in (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []
            where name == aside || name.hasPrefix(aside + "-") {
                try? moveToTrash(folder.appendingPathComponent(name))
            }
        }
        if let second {
            do {
                try moveToTrash(URL(fileURLWithPath: second))
                try? moveToTrash(URL(fileURLWithPath: second + ".identity"))
            } catch {
                // The machine's own disk has gone, so it is unlisted all the same.
                problem = String(localized: "Could not move the second disk to the Trash: \(error.localizedDescription)")
            }
        }
        if trash && owns(machine) {
            // Not where the disks stay: the machine may be put back.
            if DiskPassword.isNeeded(machine.disk) { diskSecrets.forget(machine.id.uuidString) }
            forgetSecondPassword(of: machine)
        }
        forget(machine)
    }

    /// What is kept beside a disk.
    private static let besideDisk = [".nvram", ".tpm", ".identity", ".setup", ".suspend", ".suspend.partial", ".snapshots", ".window",
                                     ".fingerprint"] + macFiles

    /// When the file was last written to, in seconds since 1970.
    private nonisolated static func written(_ path: String) -> Int? {
        var found = stat()
        return lstat(path, &found) == 0 ? found.st_mtimespec.tv_sec : nil
    }

    /// Whether a throwaway machine is still nothing but a trial of an image, with nothing in it to lose. It runs on a
    /// copy of its disk, so the disk itself is as empty as it was made: one that takes room, and has been written to
    /// since, has been used as an ordinary machine's. Any sign that the person has made it theirs counts against it, as does what cannot be told.
    func isUntouchedTrial(_ machine: Machine) -> Bool {
        guard machine.isThrowaway, machine.template != true, machine.startWithApp != true, machine.pinned != true,
              machine.secondDisk == nil, machine.notes?.isEmpty ?? true, machine.tags?.isEmpty ?? true else { return false }
        // What the launch record takes from the list, so that the comparison below cannot see it. None is set on a new
        // machine.
        guard machine.accent == nil, machine.glyph == nil, machine.sshUser?.isEmpty ?? true, machine.advanced.forward.isEmpty,
              machine.autoSuspend == nil, machine.macSuspend == nil, machine.notifyWhenQuiet == nil,
              machine.fullScreen != true, machine.immersive != true, machine.immersion == nil else { return false }
        // Renamed, or its settings changed, since it was started.
        if let started = launchRecord(of: machine.id),
           started.name != machine.name || Self.hardwareDiffers(started, now: machine) { return false }
        for kept in [".suspend", ".snapshots"] where Self.exists(URL(fileURLWithPath: machine.disk + kept)) { return false }
        var found = stat()
        guard lstat(machine.disk, &found) == 0, found.st_mode & S_IFMT == S_IFREG else { return false }
        if found.st_blocks == 0 || machine.trialDiskMade == found.st_mtimespec.tv_sec { return true }
        // One whose disk was never finished was never started. Looked at all the same, for a run that left no record.
        return machine.trialDiskMade == 0 && launchRecord(of: machine.id) == nil && Self.startsEmpty(machine.disk)
    }

    /// Whether the first megabyte, where a system or a file system says what it is, is all zeros.
    private nonisolated static func startsEmpty(_ path: String) -> Bool {
        guard let file = try? FileHandle(forReadingFrom: URL(fileURLWithPath: path)),
              let head = try? file.read(upToCount: 1 << 20) else { return false }
        try? file.close()
        return head.allSatisfy { $0 == 0 }
    }

    /// Delete a throwaway machine with its disk: the app made every file of it. One that may be more than a trial by now
    /// is kept instead, and is no longer one to throw away.
    func discard(_ machine: Machine) {
        guard isUntouchedTrial(machine) else {
            if let index = machines.firstIndex(where: { $0.id == machine.id }) {
                machines[index].throwaway = nil
                save()
            }
            return
        }
        if owns(machine) {
            for suffix in [""] + Self.besideDisk where Self.exists(URL(fileURLWithPath: machine.disk + suffix)) {
                // Seen above to have nothing on it: in the Trash, trials would only pile up.
                try? FileManager.default.removeItem(atPath: machine.disk + suffix)
            }
        }
        let id = machine.id
        running.remove(id)
        sticksMayBeIn.remove(id)
        dismissStickNotices(of: id)
        (statuses[id], since[id], usage[id], history[id], consoles[id], pictures[id], gone[id]) =
            (nil, nil, nil, nil, nil, nil, nil)
        saidMemory[id] = nil
        forget(machine, trial: true)
    }

    /// Take a machine off the list, with what the app itself kept about it. `trial` is one that was thrown away.
    func forget(_ machine: Machine, trial: Bool = false) {
        let id = machine.id
        // Its screen, traffic, names and consoles.
        for kept in [picture(of: id), capture(of: id), identityFile(of: id), launched(id), driveFile(of: id)] + logFiles(of: id) {
            try? FileManager.default.removeItem(at: kept)
        }
        (readPictures[id], consoleLooks[id]) = (nil, nil)
        machines.removeAll { $0.id == id }
        // The copy of an image made for it, unless a duplicate of it still uses that.
        if let installer = machine.installer,
           URL(fileURLWithPath: installer).deletingLastPathComponent().standardizedFileURL
               == throwaways.standardizedFileURL,
           !machines.contains(where: { $0.installer == installer }) {
            let copy = URL(fileURLWithPath: installer)
            // A stick can be written to, so that of a machine that was kept may hold work.
            if trial { try? FileManager.default.removeItem(at: copy) } else { try? moveToTrash(copy) }
            // The empty file that says it has run, where `tryOut` made one.
            try? FileManager.default.removeItem(atPath: copy.path + ".nvram")
        }
        if page == .machine(id) { page = machines.first.map { .machine($0.id) } }
        save()
    }

    /// Delete the throwaway machines that were left running and have since powered off. Ones started here are dealt
    /// with as their processes end.
    func sweepThrowaways(alive: Set<UUID>) {
        for machine in machines where machine.isThrowaway {
            let id = machine.id
            if processes[id] != nil || alive.contains(id) || making[id] != nil {
                gone[id] = nil
                continue
            }
            // For long enough that one restarting, which does not answer for a moment, is not taken for one that is off.
            gone[id, default: 0] += 1
            if gone[id]! >= 10 { discard(machine) }
        }
    }

    /// Whether "Move Disk to Trash" takes the second disk too: one among the library's disks, which no other machine
    /// has, nor one taken off the list that can be put back, and nothing is using. One from elsewhere is the person's own.
    func trashesSecondDisk(of machine: Machine) -> Bool {
        guard owns(machine), let second = machine.secondDisk, isInDisks(second),
              FileManager.default.fileExists(atPath: second) else { return false }
        return alsoUsingSecondDisk(of: machine, among: machines + TakenOff.machines).isEmpty && !Self.inUse(second)
    }

    /// What `notvm-mac` keeps beside a disk: the machine's boot memory, model and number.
    nonisolated static let macFiles = [".aux", ".hardware", ".machine"]

    /// Whether the app made the disk, rather than being pointed at it, and no other machine has it, as its disk or its
    /// second one. Nor may one taken off the list have it as its second disk, which putting that back would miss.
    func owns(_ machine: Machine) -> Bool {
        URL(fileURLWithPath: machine.disk).deletingLastPathComponent().standardizedFileURL == disks.standardizedFileURL
            && machines.filter { $0.disk == machine.disk }.count == 1
            && !(machines + TakenOff.machines).contains {
                $0.secondDisk.map(Self.standardized) == Self.standardized(machine.disk)
            }
    }

    func move(_ from: IndexSet, to: Int) {
        machines.move(fromOffsets: from, toOffset: to)
        save()
    }

    /// Files dropped on the window: one installer image is asked about, several get a machine each, and anything
    /// else is a disk.
    @discardableResult
    func accept(_ urls: [URL]) -> Bool {
        // A notice's picture let go of over the window it came from is not a file to make a machine of.
        // A machine of UTM's or Parallels' is a folder.
        let bundles = urls.filter(ForeignBundle.looks)
        for bundle in bundles {
            Task { if let id = await importBundle(bundle) { page = .machine(id) } }
        }
        let files = urls.filter {
            !$0.hasDirectoryPath && !ForeignBundle.looks(like: $0) && !$0.path.hasPrefix(shots.path + "/")
        }
        // An .img may be either; one already listed as a machine's disk is plainly that.
        if files.count == 1, let file = files.first, ["iso", "img"].contains(file.pathExtension.lowercased()),
           !Self.isForeign(file), !machines.contains(where: { $0.disk == file.path }) {
            trying = file
            return true
        }
        var taken = !bundles.isEmpty
        for url in files {
            if url.pathExtension.lowercased() == "notvm" {
                Task { if let id = await importMachine(from: url) { page = .machine(id) } }
                taken = true
            } else if ["iso", "ipsw"].contains(url.pathExtension.lowercased()) {
                if keep(installer: url) != nil { taken = true }
            } else if use(disk: url) {
                taken = true
            }
        }
        return taken
    }

    /// A machine that lasts, with an empty disk and the image in its drive.
    @discardableResult
    func keep(installer url: URL) -> UUID? {
        let name = unusedName(MachineNaming.base(forImage: url.lastPathComponent))
        let system = Machine.System.guess(from: url.lastPathComponent)
        guard let id = create(name: name, system: system, gigabytes: newDiskGigabytes, installer: url) else {
            return nil
        }
        page = .machine(id)
        return id
    }

    /// Where the copies of images that throwaway machines are given are kept.
    var throwaways: URL { store.deletingLastPathComponent().appendingPathComponent("Throwaways") }

    /// Start an image in a machine that is deleted, with its disk, when it powers off. The image itself is left as it
    /// was: a CD cannot be written to, and anything else the machine is given a copy of.
    @discardableResult
    func tryOut(_ image: URL) async -> UUID? {
        var drive = image
        // A trial runs on a copy of its disk. Where a disk takes its whole size at once, so does the copy, and both are
        // written in full before the machine starts: a small one, then, and room for the two.
        let volume = diskVolume
        let gigabytes = volume.sparse ? newDiskGigabytes : min(newDiskGigabytes, 16)
        let taken = volume.sparse ? gigabytes : gigabytes * 2
        // The copy of an image that is not a CD is on the same drive as the disk, and takes its room first.
        let copied = image.pathExtension.lowercased() == "iso" ? 0
            : (try? image.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(Int64.init) ?? 0
        if let why = volume.refusal(gigabytes, needing: Int64(taken) << 30 + copied) {
            problem = why
            return nil
        }
        if image.pathExtension.lowercased() != "iso" {
            guard !Self.isPacked(image), image.pathExtension.lowercased() != "vhd" else {
                problem = String(localized: "\(image.lastPathComponent) is a packed disk image, not an installer.")
                return nil
            }
            let folder = throwaways
            let copy = folder.appendingPathComponent("\(UUID().uuidString).img")
            // On APFS a copy takes no time and no room at first, but from another drive it is a real one.
            let message = String(localized: "Copying \(image.lastPathComponent)…")
            working.append(message)
            let failed: String? = await Task.detached {
                do {
                    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                    try FileManager.default.copyItem(at: image, to: copy)
                    // A fixed VHD that reaches here has run, or `isPacked` would have refused it. notvm tells that by
                    // what is beside the drive it is given, so the copy is given an empty file of variables.
                    if Self.endsAsFixedVHD(image) { try Data().write(to: URL(fileURLWithPath: copy.path + ".nvram")) }
                    return nil
                } catch {
                    try? FileManager.default.removeItem(at: copy)
                    return error.localizedDescription
                }
            }.value
            finished(message)
            if let failed {
                problem = String(localized: "Could not copy the image: \(failed)")
                return nil
            }
            drive = copy
        }
        // Throwing away changes is notvm's own engine's, which a macOS machine does not run on.
        var system = Machine.System.guess(from: image.lastPathComponent)
        if system == .macos { system = .linux }
        let name = String(localized: "Trying \(image.deletingPathExtension().lastPathComponent)")
        guard let id = create(name: name, system: system, gigabytes: gigabytes, installer: drive),
              let index = machines.firstIndex(where: { $0.id == id }) else {
            if drive != image {
                try? FileManager.default.removeItem(at: drive)
                try? FileManager.default.removeItem(atPath: drive.path + ".nvram")
            }
            return nil
        }
        // Marked as still being made: the app may end before the disk is there, when it takes room already.
        (machines[index].disposable, machines[index].throwaway, machines[index].trialDiskMade) = (true, true, 0)
        save()
        page = .machine(id)
        guard await diskMade(id), let index = machines.firstIndex(where: { $0.id == id }) else { return nil }
        machines[index].trialDiskMade = Self.written(machines[index].disk)
        save()
        // One that does not start has nothing to show, and the problem says why.
        if !launch(self, machines[index]) {
            if let machine = machines.first(where: { $0.id == id }) { discard(machine) }
            return nil
        }
        return id
    }

    /// Say at the foot of the window that `message` is being worked on, until `finished`.
    func beginWorking(_ message: String) { working.append(message) }

    /// Take one `message` off what is being worked on.
    func finished(_ message: String) {
        if let place = working.firstIndex(of: message) { working.remove(at: place) }
    }

    // MARK: - A running machine's screen and controls

    func picture(of id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).png")
    }

    /// A picture is asked for in `file`: one of that name that was given up is not to take this one with it.
    func shotAsked(_ file: URL, of machine: Machine) {
        lateShots[machine.id]?.remove(file)
    }

    /// A machine was asked for a picture of its screen in `file` and did not answer "ok": it may still write it.
    func shotUnanswered(_ file: URL, of machine: Machine) {
        // The library's own picture of a machine with nothing to hide may stay, however late.
        guard file != picture(of: machine.id) || hidesScreen(machine) else { return }
        lateShots[machine.id, default: []].insert(file)
    }

    /// Delete those that have been written since. Done as long as the machine runs, and once when it has ended.
    func sweepLateShots() {
        for (id, files) in lateShots {
            for file in files { try? FileManager.default.removeItem(at: file) }
            if !running.contains(id) { lateShots[id] = nil }
        }
    }

    /// Whether no picture of the machine's screen is to be kept: for its disks as it is set now, or as the run under way
    /// was started, which detaching one since has not taken out of the machine.
    func hidesScreen(_ machine: Machine) -> Bool {
        DiskPassword.hidesScreen(machine) || runRecord(of: machine.id).map(DiskPassword.hidesScreen) == true
    }

    /// Delete a picture of the screen of an encrypted machine, once read: it would show what the disk hides.
    func discardPicture(_ file: URL, of machine: Machine) {
        if hidesScreen(machine) { try? FileManager.default.removeItem(at: file) }
    }

    /// Delete whatever pictures of an encrypted machine's screen are lying about: the library's, and those of the Dock
    /// icon, the floating window and the large preview in the temporary folder, with those of further monitors. `run` is
    /// what a run that has ended was started with.
    func discardLeftPictures(of machine: Machine, run: Machine? = nil) {
        guard hidesScreen(machine) || run.map(DiskPassword.hidesScreen) == true else { return }
        let temporary = FileManager.default.temporaryDirectory
        let passing = ["dock", "float", "look"].flatMap { kind in
            let name = "notvm-\(kind)-\(machine.id.uuidString)"
            return ([""] + (1..<Machine.mostMonitors).map { ".\($0)" }).map {
                temporary.appendingPathComponent("\(name)\($0).png")
            }
        }
        for file in [picture(of: machine.id)] + passing { try? FileManager.default.removeItem(at: file) }
        pictures[machine.id] = nil
        readPictures[machine.id] = nil
    }

    func watch(_ on: Bool) {
        watchers = max(0, watchers + (on ? 1 : -1))
        if on { takePictures() }
    }

    /// Ask each running machine for a small picture of its screen, away from the main thread.
    private func takePictures() {
        let wanted = machines.filter { statuses[$0.id] != nil }.map { ($0, picture(of: $0.id)) }
        guard !wanted.isEmpty, !picturing, !stillLife else { return }
        picturing = true
        Task {
            for (machine, file) in wanted {
                let (id, disk) = (machine.id, machine.disk)
                // One that comes too late to be shown is not left lying there either.
                let hidden = hidesScreen(machine)
                defer { if hidden || hidesScreen(machine) { try? FileManager.default.removeItem(at: file) } }
                shotAsked(file, of: machine)
                guard await control(disk, "screenshot 960 \(file.path)", 2000) == "ok" else {
                    shotUnanswered(file, of: machine)
                    continue
                }
                showPicture(await Task.detached { try? Data(contentsOf: file) }.value, of: id)
            }
            picturing = false
        }
    }

    /// Show what a machine's picture file holds. A screen on which nothing moved keeps the picture it has: a new one
    /// has everything that shows it decode and draw it again.
    func showPicture(_ file: Data?, of id: UUID) {
        guard let file, machines.contains(where: { $0.id == id }) else { return }
        if let last = readPictures[id], last.picture === pictures[id], last.file == file { return }
        guard let picture = NSImage(data: file) else { return }
        readPictures[id] = (file, picture)
        pictures[id] = picture
    }

    /// Ask a running machine for something, and say so if it cannot.
    /// The question goes away from the main thread, so a machine that is slow to answer cannot freeze the app.
    func ask(_ request: String, of id: UUID, within milliseconds: Int32 = 2000) async -> Bool {
        guard let machine = machines.first(where: { $0.id == id }) else { return false }
        let answer = await control(machine.disk, request, milliseconds)
        if answer == "ok" { return true }
        if let answer {
            alert(String(localized: "“\(machine.name)” could not do that"), Self.sentence(answer))
        } else {
            notResponding(machine.name)
        }
        return false
    }

    /// Puts one request to a machine's control socket, away from the main thread; tests answer for a machine.
    @ObservationIgnored var control: (_ disk: String, _ request: String, _ milliseconds: Int32) async -> String? = { disk, request, wait in
        await Task.detached { Control.ask(disk, request, within: wait) }.value
    }

    /// Put up `message` under a heading of its own.
    func alert(_ title: String, _ message: String) {
        problem = message
        problemTitle = title
        Self.log.error("\(title, privacy: .private)")
    }

    private func notResponding(_ name: String) {
        alert(String(localized: "“\(name)” is not responding"), String(localized: "Try again, or use Force Stop."))
    }

    /// Open the ports added to a running machine's forwarding since it started. Removed ones close when it next starts.
    /// A machine found running is first asked what it has open.
    @discardableResult
    func forwardNewPorts(of machine: Machine) -> Task<Void, Never>? {
        guard statuses[machine.id] != nil else { return nil }
        return Task {
            if forwarded[machine.id] == nil {
                guard let answer = await control(machine.disk, "ports", 1000),
                      let open = Control.ports(in: answer) else { return }
                forwarded[machine.id] = Set(open.map { "\($0.host):\($0.guest)" })
            }
            let new = machine.advanced.ports.filter { forwarded[machine.id]?.contains($0) != true }
            for ports in new where await ask("forward \(ports)", of: machine.id) {
                forwarded[machine.id, default: []].insert(ports)
            }
        }
    }

    /// Ask a machine found running which ports it has open: some may have been added since it started, which its
    /// launch record does not say.
    private func noteOpenPorts(of id: UUID) {
        guard forwarded[id] == nil, let machine = machines.first(where: { $0.id == id }),
              machine.canForwardPorts else { return }
        Task {
            guard let answer = await control(machine.disk, "ports", 1000), let open = Control.ports(in: answer),
                  forwarded[id] == nil, running.contains(id) else { return }
            forwarded[id] = Set(open.map { "\($0.host):\($0.guest)" })
        }
    }

    /// Whether settings were changed that the machine as it runs does not have, and so wait for its next start. Nil
    /// when it does not run, or when what it was started with is not known.
    func changesWaiting(_ machine: Machine) -> Bool? {
        guard running.contains(machine.id), let started = resumedWith[machine.id] ?? launchRecord(of: machine.id)
        else { return nil }
        // Ports added while it runs are open already; ones taken away stay open until it starts again.
        let open = forwarded[machine.id] ?? Set(started.advanced.ports)
        return open != Set(machine.advanced.ports) || Self.hardwareDiffers(started, now: machine)
    }

    /// Whether `now` has other hardware than the machine was started with, or another keyboard, which only a start
    /// takes up. Port forwarding is left out, and a choice never made counts as the same as one made and undone.
    nonisolated static func hardwareDiffers(_ started: Machine, now: Machine) -> Bool {
        let (before, after) = (plain(started), plain(now))
        return before.keyboard != after.keyboard || before.fanNoise != after.fanNoise
            || keepingLaunchedHardware(before, now: after) != after
    }

    /// `machine` with each setting that says nothing left unsaid.
    private nonisolated static func plain(_ machine: Machine) -> Machine {
        var plain = machine
        for key: WritableKeyPath<Machine, Bool?> in [
            \.microphone, \.camera, \.vulkan, \.shareWritable, \.helper, \.printing, \.printingOpens, \.disposable,
            \.throwaway, \.returnMemory, \.captureMouse, \.touchpad, \.stealth, \.armProcessorID, \.offline,
            \.background, \.batterySaver, \.template, \.lightSensor, \.fanNoise,
        ] where plain[keyPath: key] == false {
            plain[keyPath: key] = nil
        }
        if plain.setupScreen == true { plain.setupScreen = nil }
        if plain.cores == .any { plain.cores = nil }
        if plain.custom == Machine.Hardware() { plain.custom = nil }
        var developer = plain.advanced
        developer.forward = ""
        if developer.debugLog == false { developer.debugLog = nil }
        if developer.sandbox == true { developer.sandbox = nil }
        if developer.clockFrozen == false { developer.clockFrozen = nil }
        if developer.blockTimeServers == true { developer.blockTimeServers = nil }
        plain.developer = developer == Machine.Developer() ? nil : developer
        return plain
    }

    func togglePause(_ id: UUID) {
        guard let status = statuses[id] else { return }
        Task { if await ask(status.paused ? "resume" : "pause", of: id) { refresh() } }
    }

    /// Machines being written out, which takes a while for one with much memory.
    private(set) var suspending: Set<UUID> = []
    /// The machine Suspend All is saving now, by name, which the foot of the window says.
    var suspendingAllAt: String?
    /// The round of Suspend All under way, which anyone else who asks for one waits for.
    @ObservationIgnored var suspendingAll: Task<SuspendRound, Never>?
    /// The saving of each machine in `suspending`, for whoever else asks for it.
    @ObservationIgnored private var writing: [UUID: Task<Bool, Never>] = [:]
    /// The process of each machine that was saved, until it is no longer counted as running.
    @ObservationIgnored var saved: [UUID: Int32] = [:]

    /// Whether the machine as it is counted now has been saved, and so is only waiting to be missed.
    func wasSaved(_ id: UUID) -> Bool {
        running.contains(id) && saved[id] != nil && saved[id] == statuses[id]?.pid ?? 0
    }

    /// Save a running machine beside its disk and end it; the next start carries on from there. `saved` is told once
    /// that has worked.
    func suspend(_ id: UUID, saved: (@MainActor () -> Void)? = nil) {
        restarts[id] = nil
        guard !wasSaved(id), let write = beginWriting(id) else { return }
        Task { if await write.value { saved?() } }
    }

    /// The same, waited for. Says whether the machine was saved, also when it was already being saved.
    func suspendAndWait(_ id: UUID) async -> Bool {
        restarts[id] = nil
        if wasSaved(id) { return true }
        if let write = writing[id] ?? beginWriting(id) { return await write.value }
        return false
    }

    /// Note the machine as being saved, and save it. Nil when it is noted already.
    private func beginWriting(_ id: UUID) -> Task<Bool, Never>? {
        if let machine = machines.first(where: { $0.id == id }), let why = Self.whyNeverSaved(asStarted(machine)) {
            alert(String(localized: "Cannot suspend “\(machine.name)”"), why)
            return nil
        }
        guard suspending.insert(id).inserted else { return nil }
        let write = Task {
            defer { writing[id] = nil }
            return await writeState(of: id)
        }
        writing[id] = write
        return write
    }

    /// Ask a machine noted in `suspending` to save itself.
    private func writeState(of id: UUID) async -> Bool {
        defer { suspending.remove(id) }
        // The last look at the screen, for the snapshots made while it sleeps.
        if let machine = machines.first(where: { $0.id == id }), machine.hasControls, !stillLife {
            let (disk, file) = (machine.disk, picture(of: id))
            shotAsked(file, of: machine)
            if await control(disk, "screenshot 960 \(file.path)", 2000) != "ok" { shotUnanswered(file, of: machine) }
            pictures[id] = (try? Data(contentsOf: file)).flatMap(NSImage.init(data:))
            discardPicture(file, of: machine)
        }
        // The answer comes once the machine's memory has been written.
        guard await ask("suspend", of: id, within: 600_000) else { return false }
        saved[id] = statuses[id]?.pid ?? 0
        noteResumeWorked(id)
        keepLaunchedHardware(of: id)
        refresh()
        return true
    }

    private func launched(_ id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).launched.json")
    }

    /// When the run of a machine's process began; tests say.
    @ObservationIgnored var runStarted: (Int32) -> Date? = Control.runStarted

    /// A machine found running may have been started outside the app since its record was written, and the record of an
    /// earlier run must not be applied to this one. The app writes or touches the record just before it starts a
    /// machine, so a run that began at any other time is not the record's.
    private func dropStaleLaunchRecord(of id: UUID, pid: Int32) {
        guard let written = (try? FileManager.default.attributesOfItem(atPath: launched(id).path))?[.modificationDate]
                as? Date, let began = runStarted(pid) else { return }
        if !(-2...30).contains(began.timeIntervalSince(written)) {
            try? FileManager.default.removeItem(at: launched(id))
        }
    }

    /// What a machine was resumed with, where its record says other hardware or there is none. A resume that fails
    /// needs the record as it is; one that works shows that this is what the saved state fitted.
    @ObservationIgnored private var resumedWith: [UUID: Machine] = [:]

    /// Write down what a machine is about to be started with. One that resumes keeps the record of what it was first
    /// started with, which is marked as this run's, unless the hardware differs: then it may be an earlier run's.
    func noteLaunch(of machine: Machine) {
        let file = launched(machine.id)
        resumedWith[machine.id] = nil
        if !isSuspended(machine) {
            try? JSONEncoder().encode(machine).write(to: file)
        } else if let started = launchRecord(of: machine.id), !Self.hardwareDiffers(started, now: machine) {
            try? FileManager.default.setAttributes([.modificationDate: Date.now], ofItemAtPath: file.path)
        } else {
            resumedWith[machine.id] = machine
        }
    }

    /// The run that was resumed has been saved again, so what it was started with takes the record's place.
    private func noteResumeWorked(_ id: UUID) {
        guard let machine = resumedWith.removeValue(forKey: id) else { return }
        try? JSONEncoder().encode(machine).write(to: launched(id))
    }

    /// Keep the launch record in step with how a run ended. A run that suspended the machine leaves its settings as that
    /// run had them, and one that left no saved state leaves no record to be applied to a later one. A saved state from
    /// before this run is a resume that failed, which changes nothing by itself.
    func settleLaunchRecord(of id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }), machine.disposable != true else { return }
        let state = Self.savedState(of: machine.disk)
        if let written = (try? FileManager.default.attributesOfItem(atPath: state))?[.modificationDate] as? Date {
            if let started = since[id], written >= started {
                noteResumeWorked(id)
                keepLaunchedHardware(of: id)
            }
        } else if FileManager.default.fileExists(atPath: machine.disk), !Self.inUse(machine.disk) {
            // Not while something holds the disk: a machine that is slow to answer is still running, and may yet be
            // suspended. Nor with the disk out of reach, where a saved state could not be seen.
            try? FileManager.default.removeItem(at: launched(id))
        }
    }

    /// The settings the machine was started with, where this app started it and they are kept.
    func launchRecord(of id: UUID) -> Machine? {
        (try? Data(contentsOf: launched(id))).flatMap { try? JSONDecoder().decode(Machine.self, from: $0) }
    }

    /// What the run now under way was started with, where that is known: for one resumed with other settings, those.
    func runRecord(of id: UUID) -> Machine? { resumedWith[id] ?? launchRecord(of: id) }

    /// Put `picture` up as the last of the machine's screen.
    func keepPicture(_ picture: NSImage?, of id: UUID) { pictures[id] = picture }

    /// `machine` with the hardware of its launch record put back, when that is not what it has now.
    func asLaunched(_ machine: Machine) -> Machine? {
        guard let started = launchRecord(of: machine.id) else { return nil }
        var kept = Self.keepingLaunchedHardware(started, now: machine)
        // The record may be of a run between the two whose changes were thrown away, which this one's are not to be.
        (kept.disposable, kept.throwaway, kept.template) = (machine.disposable, machine.throwaway, machine.template)
        return kept == machine ? nil : kept
    }

    /// Whether the run now under way was started with what the clipboard and file helper needs, which a change to the
    /// setting since does not alter. A machine started before this run of the app is asked about through its record.
    func servesHelper(_ id: UUID) -> Bool {
        if processes[id] != nil, let started = startedWithHelper[id] { return started }
        return launchRecord(of: id)?.helper == true
    }

    /// Put back the hardware a suspended machine was started with, and start it, so that it carries on.
    func resumeAsSuspended(_ id: UUID) {
        keepLaunchedHardware(of: id)
        guard let machine = machines.first(where: { $0.id == id }) else { return }
        _ = launch(self, machine)
    }

    /// Settings changed while the machine ran do not fit its saved state, which only the hardware it was started
    /// with can carry on from: put that hardware back.
    private func keepLaunchedHardware(of id: UUID) {
        guard let index = machines.firstIndex(where: { $0.id == id }),
              let kept = asLaunched(machines[index]) else { return }
        machines[index] = kept
        save()
    }

    /// `now` with the hardware it was started with (`started`) put back. What is not hardware stays as it is now: the
    /// choices that are not part of a saved state, and what the app noted or the person changed while it ran (its pin,
    /// tags, Mac rule and when it last started, which the launch record, written just before that, cannot know).
    nonisolated static func keepingLaunchedHardware(_ started: Machine, now: Machine) -> Machine {
        // A safe start was made with less than the machine has, and none of that is ever put back into it.
        if started.safeStart == true { return now }
        var kept = started
        kept.name = now.name
        kept.notes = now.notes
        kept.notifyWhenQuiet = now.notifyWhenQuiet
        kept.rendererCrashes = now.rendererCrashes
        kept.autoSuspend = now.autoSuspend
        kept.startWithApp = now.startWithApp
        kept.fullScreen = now.fullScreen
        kept.immersive = now.immersive
        kept.immersion = now.immersion
        kept.keyboard = now.keyboard
        // Heard on the Mac, and no part of a saved state.
        kept.fanNoise = now.fanNoise
        kept.disk = now.disk
        // The list's, always: a record can be from before an earlier version dropped it and ran the machine without.
        (kept.diskBytes, kept.diskGrown, kept.diskGrownMost) = (now.diskBytes, now.diskGrown, now.diskGrownMost)
        kept.macSuspend = now.macSuspend
        kept.lastStarted = now.lastStarted
        kept.volume = now.volume
        kept.use = now.use
        kept.pinned = now.pinned
        kept.tags = now.tags
        kept.accent = now.accent
        kept.glyph = now.glyph
        kept.sshUser = now.sshUser
        // The forwarded ports are this Mac's side of the network, and no part of a saved state.
        if kept.advanced.forward != now.advanced.forward { kept.advanced.forward = now.advanced.forward }
        return kept
    }

    static func savedState(of disk: String) -> String { disk + ".suspend" }

    func isSuspended(_ machine: Machine) -> Bool {
        _ = stateRevision
        return !running.contains(machine.id) && machine.disposable != true
            && FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk))
    }

    /// Forget where a suspended machine was: its next start is a fresh one, as after cutting the power.
    func discardSavedState(of machine: Machine) {
        do {
            try FileManager.default.removeItem(atPath: Self.savedState(of: machine.disk))
        } catch {
            problem = String(localized: "Could not discard the saved state: \(error.localizedDescription)")
        }
        stateRevision += 1
    }

    /// The machine's window takes over its display and the keyboard; its own shortcut brings the Mac back.
    func enterImmersive(_ id: UUID) {
        showWindow(of: id)
        Task { _ = await ask("immersive on", of: id) }
    }

    func sendControlAltDelete(_ id: UUID) {
        Task {
            guard await ask("key ctrl+alt+delete", of: id) else { return }
            Notices.shared.post(String(localized: "Sent Control-Alt-Delete"), symbol: "keyboard")
        }
    }

    /// Text as `notvm ctl` writes what it types: one line, with breaks and tabs spelled out.
    nonisolated static func typed(_ text: String) -> String {
        text.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\n", with: "\\n")
            .replacingOccurrences(of: "\r", with: "\\n")
            .replacingOccurrences(of: "\t", with: "\\t")
    }

    /// Type what the Mac's clipboard holds into the machine.
    func typeClipboard(into id: UUID, from clipboard: NSPasteboard = .general) {
        guard let text = clipboard.string(forType: .string), !text.isEmpty else { return }
        let line = Self.typed(text)
        guard line.utf8.count < 60_000 else {
            problem = String(localized: "The clipboard holds too much to type.")
            return
        }
        // The machine answers once it has taken the text, which it then goes on typing.
        let said = text.count == 1 ? String(localized: "Typing 1 character into the machine")
            : String(localized: "Typing \(text.count) characters into the machine")
        Task {
            guard await ask("type \(line)", of: id) else { return }
            Notices.shared.post(said, symbol: "keyboard")
        }
    }

    /// Asks whether to import a machine whose file was opened; tests answer for themselves.
    @ObservationIgnored var confirmImport: @MainActor (String) -> Bool = { name in
        NSApp?.activate()
        return Library.importAlert(name).runModal() == .alertFirstButtonReturn
    }

    /// Asks whether to read the other files an image names; tests answer for themselves.
    @ObservationIgnored var confirmFollow: @MainActor (FollowQuestion) -> Bool = { question in
        guard let app = NSApp else { return false }
        app.activate()
        let alert = NSAlert()
        alert.messageText = question.title
        alert.informativeText = question.text
        if let all = question.all {
            let list = NSTextView.scrollableTextView()
            list.frame = NSRect(x: 0, y: 0, width: 320, height: 160)
            if let text = list.documentView as? NSTextView {
                text.string = all
                text.isEditable = false
            }
            alert.accessoryView = list
        }
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.addButton(withTitle: String(localized: "Use"))
        return alert.runModal() == .alertSecondButtonReturn
    }

    /// Whether links may do things without being asked about, which the settings say. Tests say it themselves.
    @ObservationIgnored var linksAllowed: () -> Bool = { UserDefaults.app.bool(forKey: Settings.allowLinks) }
    /// Asks whether a link may do what it says, once links are not allowed to; tests answer for themselves.
    @ObservationIgnored var confirmLink: @MainActor (MachineLink) -> Bool = { link in
        NSApp?.activate()
        let alert = NSAlert()
        alert.messageText = String(localized: "Allow this link to control a machine?")
        alert.informativeText = String(localized: """
            A web page or another app asked notvm to \(link.sentence). If you did not ask for that, choose Don’t Allow. \
            To stop being asked, turn on “Allow links to control machines” in Settings.
            """)
        alert.addButton(withTitle: String(localized: "Don’t Allow"))
        alert.addButton(withTitle: String(localized: "Allow"))
        return alert.runModal() == .alertSecondButtonReturn
    }

    /// Do what a `notvm://` address says, if the person allows it. Stopping is a polite shutdown, never a forced one,
    /// because any web page can open an address.
    @discardableResult
    func follow(_ link: MachineLink) -> Task<Void, Never> {
        Task {
            await firstLook?.value
            guard !link.needsConfirmation(linksAllowed: linksAllowed()) || confirmLink(link) else { return }
            act(on: link)
        }
    }

    private func act(on link: MachineLink) {
        guard let machine = machines.first(where: { $0.name.caseInsensitiveCompare(link.machine) == .orderedSame }) else {
            problem = String(localized: "No machine is called \"\(link.machine)\".")
            return
        }
        switch link.verb {
        case .start: if !running.contains(machine.id) { start(machine) }
        case .stop: if running.contains(machine.id) { shutDown(machine.id) }
        case .pause: if running.contains(machine.id), statuses[machine.id]?.paused != true { togglePause(machine.id) }
        case .resume: if running.contains(machine.id), statuses[machine.id]?.paused == true { togglePause(machine.id) }
        case .screenshot: if running.contains(machine.id), machine.hasControls { saveScreenshot(of: machine.id) }
        case .show: page = .machine(machine.id)
        }
    }

    /// Bring the machine's own window to the front.
    func showWindow(of id: UUID) {
        guard let pid = statuses[id]?.pid ?? processes[id]?.processIdentifier else { return }
        NSRunningApplication(processIdentifier: pid)?.activate()
    }

    private func keepAwake(_ wanted: Bool) {
        if wanted, awake == nil {
            awake = ProcessInfo.processInfo.beginActivity(
                options: .idleSystemSleepDisabled, reason: "A virtual machine is running")
        } else if !wanted, let activity = awake {
            ProcessInfo.processInfo.endActivity(activity)
            awake = nil
        }
    }

    /// Keep the machine's last picture of its screen with the snapshot just made of its disk. The machine is off by
    /// then, so this is how its screen looked when it last ran (or was suspended); nothing is asked of the guest.
    func keepPicture(for machine: Machine, with name: String) {
        guard !stillLife, !hidesScreen(machine) else { return }
        SnapshotPictures.keep(picture(of: machine.id), disk: machine.disk, name: name)
    }

    /// A snapshot named for the time. Says whether it was taken.
    @discardableResult
    func takeSnapshot(of machine: Machine) async -> Bool {
        await snapshot("save", AutoSnapshots.formatter().string(from: .now), of: machine)
    }

    func capture(of id: UUID) -> URL {
        store.deletingLastPathComponent().appendingPathComponent("\(id.uuidString).pcap")
    }

    /// Type a line on the machine's serial console.
    func type(_ line: String, into id: UUID) {
        // Ctrl-A starts the console's own commands, which the buttons are for.
        send(line.replacingOccurrences(of: "\u{1}", with: "") + "\r", to: id)
    }

    /// Press the power button: the system in the machine shuts itself down. Asked for by the person, so it stays off.
    func shutDown(_ id: UUID) {
        restarts[id] = nil
        noteShutDown(of: id)
        powerButton(self, id)
    }

    /// What has been asked to shut down and is waited for (see `Library+ShutDown.swift`).
    @ObservationIgnored var shutDownsAsked: [UUID: ShutDownAsked] = [:]

    /// What presses it; tests catch it.
    @ObservationIgnored var powerButton: @MainActor (Library, UUID) -> Void = {
        $0.request("shutdown", else: "\u{1}p", of: $1)
    }

    /// Cut the power, as holding the button of a real computer would.
    func forceStop(_ id: UUID) {
        forced.insert(id)
        restarts[id] = nil
        request("stop", else: "\u{1}x", of: id)
    }

    /// Whether the serial console can be typed into: only that of a machine this run of the app started.
    func hasConsole(_ id: UUID) -> Bool { inputs[id] != nil }

    /// Ask over the control socket; a disposable machine beside another on the same disk has none, and is asked
    /// through its console. The question goes away from the main thread, and a machine that does not answer is said so.
    func request(_ request: String, else keys: String, of id: UUID) {
        guard let machine = machines.first(where: { $0.id == id }) else { return }
        if processes[id] != nil && machine.disposable == true {
            send(keys, to: id)
            return
        }
        let disk = machine.disk
        Task {
            let answer = await Task.detached { Control.ask(disk, request, within: 2000) }.value
            guard answer == nil, running.contains(id) else { return }
            // A pid the socket gave is checked again now, as it may have been given to another program since.
            let reported = statuses[id].map(\.pid).flatMap { Control.isMachine($0) ? $0 : nil }
            if request == "stop", let pid = processes[id]?.processIdentifier ?? reported {
                // Cutting the power has to work on a machine that has hung.
                kill(pid, SIGKILL)
            } else if inputs[id] != nil {
                send(keys, to: id)
            } else {
                restarts[id] = nil
                endShutDownWait(of: id)
                notResponding(machine.name)
            }
        }
    }

    /// The pipe a machine started here is typed into through. A machine that has died no longer reads it, and writing
    /// to it then must be an error that is passed over, not a signal that ends the app.
    nonisolated static func machineInput() -> Pipe {
        let pipe = Pipe()
        _ = fcntl(pipe.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1)
        return pipe
    }

    private func send(_ keys: String, to id: UUID) {
        try? inputs[id]?.fileHandleForWriting.write(contentsOf: Data(keys.utf8))
    }

    private var polling = false
    private var missed: [UUID: Int] = [:]
    /// Whether a pid is a machine's process at this moment; tests say.
    @ObservationIgnored var isMachine: @MainActor (Int32) -> Bool = { Control.isMachine($0) }

    /// Whether a notification is wanted now: the person asked to be told, and is not looking at the app.
    private var tells: Bool {
        !appIsInFront() && UserDefaults.app.object(forKey: Settings.notify) as? Bool ?? true
    }

    /// Tell the user a download has ended, under the same setting as a stopped machine.
    func announceDownload(title: String, body: String, id: String) {
        if tells { notify(title, body, id) }
    }

    /// Tell the user a machine has stopped, if they asked to be told and are not looking at the app.
    private func announceStop(_ id: UUID) {
        guard tells, let machine = machines.first(where: { $0.id == id }) else { return }
        // A machine that left a saved state was suspended, not stopped. Who suspended it on its own says so.
        if machine.disposable != true, FileManager.default.fileExists(atPath: Self.savedState(of: machine.disk)) { return }
        notify(machine.name, String(localized: "The machine has stopped."), id.uuidString)
    }

    /// Posts a notification; tests catch it.
    @ObservationIgnored var notify: @MainActor (_ title: String, _ body: String, _ id: String) -> Void = {
        guard Bundle.main.bundleIdentifier != nil else { return }
        post(title: $0, body: $1, id: $2)
    }
    /// Whether the person is looking at the app, and so needs no notification; tests say.
    @ObservationIgnored var appIsInFront: @MainActor () -> Bool = { NSApp?.isActive ?? true }

    nonisolated static func post(title: String, body: String, id: String) {
        let center = UNUserNotificationCenter.current()
        center.requestAuthorization(options: [.alert, .sound]) { granted, _ in
            guard granted else { return }
            let content = NotificationRoute.content(title: title, body: body, id: id)
            center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
        }
    }

    /// Say that the app suspended a machine by itself, and why. Only once it has.
    func announceSuspend(of machine: Machine, why: String) {
        notify(machine.name, String(localized: "Suspended. \(why)"), machine.id.uuidString + ".suspend")
    }

    /// What each running machine's load looks like, for those that are to be told of or suspended.
    @ObservationIgnored private var quiet: [UUID: Quiet] = [:]
    /// Says that a machine has gone quiet; tests catch it.
    @ObservationIgnored var announceQuiet: @MainActor (Machine) -> Void = { machine in
        guard Bundle.main.bundleIdentifier != nil, !(NSApp?.isActive ?? true) else { return }
        post(title: machine.name, body: String(localized: "The machine has gone quiet. Its work may be finished."),
             id: machine.id.uuidString + ".quiet")
    }

    /// Whether a window of the machine of process `pid` is on the screen; tests say.
    @ObservationIgnored var windowVisible: (Int32) -> Bool = { WindowSight.isOnScreen(pid: $0) }
    /// Suspends a machine that was set to be, and says so; tests catch it.
    @ObservationIgnored var autoSuspended: @MainActor (Library, Machine, Machine.AutoSuspend) -> Void = { library, machine, rule in
        let why = rule.when == .idle ? String(localized: "It was idle for \(rule.minutes) minutes.")
            : String(localized: "Its window was out of sight for \(rule.minutes) minutes.")
        library.suspend(machine.id) { [weak library] in library?.announceSuspend(of: machine, why: why) }
    }
    @ObservationIgnored private var suspendTried: [UUID: Date] = [:]
    /// When each machine was last suspended for the Mac's sake, which a failed one is not tried again straight away.
    @ObservationIgnored var macSuspendTried: [UUID: Date] = [:]
    /// How long after an automatic suspend that did not work the next is tried.
    nonisolated static let suspendRetry: TimeInterval = 300

    /// Look at the processor time and window of each running machine that is to be told of when it goes quiet or
    /// suspended when it is idle or unseen. Told of: busy for a minute or more, then idle for as many minutes as it was
    /// set to, said once until it is busy again.
    func watchQuiet(now: Date = .now) {
        for id in running {
            guard let machine = machines.first(where: { $0.id == id }),
                  machine.notifyWhenQuiet != nil || machine.autoSuspend != nil,
                  statuses[id]?.paused != true, let usage = usage[id] else {
                quiet[id] = nil
                continue
            }
            var watch = quiet[id] ?? Quiet()
            watch.add(load: usage.cores / Double(max(1, machine.cpus)), now: now)
            let rule = machine.hasControls ? machine.autoSuspend : nil
            if rule?.when == .unseen, let pid = statuses[id]?.pid ?? processes[id]?.processIdentifier {
                // The small window is a way of seeing it too.
                watch.add(windowVisible: windowVisible(pid) || floating == id, now: now)
            }
            if let minutes = machine.notifyWhenQuiet, watch.finishedWork(after: minutes, now: now) {
                announceQuiet(machine)
                watch.rearm()
            }
            quiet[id] = watch
            if let rule, !suspending.contains(id), !stillLifeOrBusy(id), restarts[id] == nil,
               rule.when == .idle ? watch.idle(for: rule.minutes, now: now) : watch.unseen(for: rule.minutes, now: now),
               suspendTried[id].map({ now.timeIntervalSince($0) >= Self.suspendRetry }) ?? true {
                suspendTried[id] = now
                autoSuspended(self, machine, rule)
            }
        }
        for id in quiet.keys where !running.contains(id) { quiet[id] = nil; suspendTried[id] = nil }
    }

    /// Whether something is being done to the machine's disk, which is not the time to suspend it.
    private func stillLifeOrBusy(_ id: UUID) -> Bool { busy.contains(id) }

    /// Delete the snapshots the app took by itself, which gives their room back. Not while the machine runs or is being
    /// worked on, and never those a person made or wrote a note on.
    func deleteAutomaticSnapshots(of machine: Machine) async {
        guard !running.contains(machine.id), activity[machine.id] == nil else { return }
        activity[machine.id] = String(localized: "Deleting snapshots…")
        defer { activity[machine.id] = nil }
        await loadSnapshots(machine)
        for name in AutoSnapshots.own(snapshots[machine.id] ?? [], disk: machine.disk) {
            guard await snapshotTool([machine.disk, "delete", name]) != nil else { break }
        }
        await loadSnapshots(machine)
    }

    func refresh() {
        Task { await poll() }
        if schedulesItself, Date.now.timeIntervalSince(lastScheduleLook) >= SnapshotSchedule.lookEvery,
           SnapshotSchedule.interval != .never {
            Task { await takeScheduledSnapshots() }
        }
    }

    /// Why each machine's last scheduled snapshot failed, until a snapshot of it works or the person dismisses it.
    var scheduledFailures: [UUID: String] = [:]
    /// When the app last looked at which machines are due a snapshot, and when it last tried for each.
    @ObservationIgnored private var lastScheduleLook = Date.distantPast
    /// Whether the app looks for itself, every few minutes; tests call `takeScheduledSnapshots` at times of their own.
    @ObservationIgnored var schedulesItself = true
    @ObservationIgnored private var scheduleTried: [UUID: Date] = [:]

    /// Take the snapshot each machine that is off is due, if the person asked for them. A try that fails is not shown
    /// as a problem, as nobody asked at that moment: the machine's page says so, and it is made again an hour on.
    func takeScheduledSnapshots(now: Date = .now) async {
        lastScheduleLook = now
        let interval = SnapshotSchedule.interval
        guard interval != .never, !stillLife else { return }
        await firstLook?.value
        for machine in machines {
            guard SnapshotSchedule.eligible(machine, running: running.contains(machine.id), busy: busy.contains(machine.id)),
                  restarts[machine.id] == nil,
                  FileManager.default.fileExists(atPath: machine.disk),
                  scheduleTried[machine.id].map({ now.timeIntervalSince($0) >= SnapshotSchedule.retryAfter }) ?? true
            else { continue }
            // Nobody asked at this moment, so what goes wrong is kept for the machine's page rather than put up.
            func note(_ why: String) { scheduledFailures[machine.id] = why }
            await loadSnapshots(machine, quietly: note)
            // Not known, so not done: the list could not be read.
            guard let names = snapshots[machine.id],
                  SnapshotSchedule.isDue(last: SnapshotSchedule.last(in: names), now: now, interval: interval) else { continue }
            scheduleTried[machine.id] = now
            // Rechecked: a machine may have been started while the list was read.
            guard !running.contains(machine.id), activity[machine.id] == nil else { continue }
            activity[machine.id] = String(localized: "Taking a snapshot…")
            if await autoSnapshot(machine, .scheduled, now: now, quietly: note) { scheduleTried[machine.id] = nil }
            activity[machine.id] = nil
        }
    }

    /// Ask every machine whether it is running, away from the main thread: one that has hung must not freeze the app.
    private func poll() async {
        guard !polling, !stillLife else { return }
        polling = true
        defer { polling = false }
        let asked = machines.map { ($0.id, $0.disk) }
        let found = await Task.detached {
            var answers: [UUID: Control.Status] = [:], taken: [UUID: UInt64] = [:]
            for (id, disk) in asked {
                answers[id] = Control.status(disk, within: 1000)
                guard answers[id] != nil else { continue }
                taken[id] = Control.ask(disk, "memory", within: 1000).flatMap(Control.memory(in:))
            }
            return (answers, taken)
        }.value
        apply(found.0, taken: found.1)
    }

    /// Take in who answered, and what memory each said it takes. Tests call it with answers of their own.
    func apply(_ asked: [UUID: Control.Status], taken: [UUID: UInt64] = [:]) {
        // Machines started here are known from their processes; the others answer on their sockets. One that is slow
        // to answer is not taken for a stopped one.
        var answers = asked
        for machine in machines where answers[machine.id] == nil {
            if processes[machine.id]?.isRunning == true {
                answers[machine.id] = statuses[machine.id]
            } else if running.contains(machine.id) {
                // A machine seen running has to miss two answers in a row before it counts as stopped, and never does
                // while the process that last answered is there: on a busy Mac an answer can take seconds.
                missed[machine.id, default: 0] += 1
                let alive = statuses[machine.id].map { isMachine($0.pid) } ?? false
                if missed[machine.id]! < 2 || alive { answers[machine.id] = statuses[machine.id] }
            }
        }
        for (id, _) in asked { missed[id] = nil }
        sweepThrowaways(alive: Set(answers.keys))
        sweepAnswers()
        // Two machines on one disk (disposable ones) would both be given the answer of the first.
        let found = Set(machines.filter { processes[$0.id] != nil || answers[$0.id] != nil }.map(\.id))
        // `mute` is asked apart from `status` and can be too slow on its own.
        for (id, answer) in answers where answer.muted == nil && answer.pid == statuses[id]?.pid {
            answers[id]?.muted = statuses[id]?.muted
        }
        for (id, answer) in answers where answer.volume == nil && answer.pid == statuses[id]?.pid {
            answers[id]?.volume = statuses[id]?.volume
        }
        // A machine that is reset runs on in another process, with another window.
        for (id, answer) in answers where answer.pid != statuses[id]?.pid {
            noteWindow(of: id, pid: answer.pid)
            if !stillLife { noteLiveScreen(of: id) }
        }
        for (id, answer) in answers where answer.unplugged == nil && answer.pid == statuses[id]?.pid {
            answers[id]?.unplugged = statuses[id]?.unplugged
        }
        if statuses != answers { statuses = answers }
        // A machine that answers has opened its disk.
        for id in Set(toKeep.keys).union(toKeepSecond.keys) where answers[id] != nil { opened(id) }
        Recordings.shared.match(answers)
        if running != found {
            for id in found.subtracting(running) {
                since[id] = .now
                if let pid = answers[id]?.pid { dropStaleLaunchRecord(of: id, pid: pid) }
                noteOpenPorts(of: id)
            }
            for id in running.subtracting(found) {
                if let machine = machines.first(where: { $0.id == id }) { discardLeftPictures(of: machine) }
                settleLaunchRecord(of: id)
                sticksMayBeIn.remove(id)
                dismissStickNotices(of: id)
                saved[id] = nil
                discardCopiedPictures(of: id)
                forgetWindow(of: id)
                graphicsTrouble[id] = nil
                // What this run had open says nothing of the next, which may be started outside the app.
                forwarded[id] = nil
                since[id] = nil
                usage[id] = nil
                saidMemory[id] = nil
                history[id] = nil
                // One that is about to be started again has not stopped, as far as anyone need be told.
                if restarts[id] == nil { announceStop(id) }
            }
            running = found
            Recordings.shared.end(except: found)
            NSApp?.dockTile.badgeLabel = running.isEmpty ? nil : String(running.count)
        }
        // With the schedule turned off there is nothing left to be failing.
        if !scheduledFailures.isEmpty, SnapshotSchedule.interval == .never { scheduledFailures = [:] }
        advanceRestarts()
        advanceShutDowns()
        easeMachines()
        for id in running {
            // Only the machine's own process: the one this app started may be a supervisor around it.
            guard let pid = answers[id]?.pid else { continue }
            if let bytes = taken[id] {
                saidMemory[id] = (pid, bytes)
            } else if saidMemory[id]?.pid != pid {
                saidMemory[id] = nil
            }
            usage[id] = meter.read(pid, taken: saidMemory[id]?.bytes)
            if let now = usage[id] {
                history[id] = Array(((history[id] ?? []) + [now]).suffix(Self.historyLength))
            }
        }
        refreshDockPicture()
        watchQuiet()
        tickVolumes()
        tickUse()
        tickRoom()
        keepAwake(KeepAwake.isWanted(for: running))
        ticks += 1
        // No pictures of screens nobody can see: the app's windows may all be covered, by a machine's own for one.
        // The pages that show them are in the main window; the small window being seen says nothing of it.
        if watchers > 0 && ticks % 2 == 0 && mainWindowShown() { takePictures() }
        readConsoles()
    }

    /// Which log was read, and how far it had come.
    struct ConsoleLook: Equatable {
        let file: UInt64
        let size: Int64
        let seconds, nanoseconds: Int
    }

    /// What each running machine has printed on its serial console.
    func readConsoles() {
        for id in running { readConsole(id) }
    }

    /// The same for one that is not running, from the log of its last run.
    func loadConsole(_ id: UUID) {
        if !running.contains(id) { readConsole(id) }
    }

    private func readConsole(_ id: UUID) {
        guard let file = Self.openToRead(log(of: id)) else { return }
        defer { try? file.close() }
        // Most machines print nothing for hours, and the codes are slow to take out.
        var now = stat()
        guard fstat(file.fileDescriptor, &now) == 0 else { return }
        let look = ConsoleLook(file: now.st_ino, size: now.st_size, seconds: now.st_mtimespec.tv_sec,
                               nanoseconds: now.st_mtimespec.tv_nsec)
        // A log read before its machine was known to run is read once more, for the look for trouble with its 3D.
        if consoles[id] != nil, consoleLooks[id] == look, !running.contains(id) || graphicsTrouble[id] != nil { return }
        consoleLooks[id] = look
        consoleReads += 1
        let size = (try? file.seekToEnd()) ?? 0
        try? file.seek(toOffset: size > 20_000 ? size - 20_000 : 0)
        let text = String(decoding: (try? file.readToEnd()) ?? Data(), as: UTF8.self)
        let plain = text.replacingOccurrences(
            of: "\u{1B}\\[[0-9;?=]*[A-Za-z]", with: "", options: .regularExpression
        ).replacingOccurrences(of: "\r", with: "")
        if consoles[id] != plain { consoles[id] = plain }
        if running.contains(id) {
            lookForGraphicsTrouble(in: plain, of: id)
            lookForForgottenFingerprints(of: id)
        }
    }
}

// MARK: - Pictures of the app

extension Library {
    /// What a made-up machine is doing, for a picture of the app.
    struct Pose {
        var running = false
        var paused = false
        /// The process it is said to run in; none that exists, unless a test needs one.
        var pid: Int32 = 0
        /// The last minute of use, oldest first.
        var usage: [Usage] = []
        var since: Date?
        var picture: NSImage?
        var console: String?
        var snapshots: [String]?
        var snapshotSizes: [String: Int64] = [:]
        var snapshotPictures: [String: NSImage] = [:]
        /// The machine's answer to `address`.
        var address: String?
        /// What is being done to its disk, as `activity` says it.
        var activity: String?
        var suspending = false
    }

    /// Show work under way that no machine's page shows. Only for a library whose `stillLife` is set.
    func pose(working messages: [String]) {
        precondition(stillLife, "a library that watches real machines is not posed")
        working = messages
    }

    /// Show a posed machine as saying how loud it is.
    func poseVolume(_ id: UUID, _ percent: Int) {
        precondition(stillLife, "a library that watches real machines is not posed")
        statuses[id]?.muted = false
        statuses[id]?.volume = percent
    }

    /// Show `id` as doing what `pose` says. Only for a library whose `stillLife` is set, which nothing then undoes.
    func pose(_ id: UUID, _ pose: Pose) {
        precondition(stillLife, "a library that watches real machines is not posed")
        if pose.running {
            running.insert(id)
            statuses[id] = Control.Status("\(pose.paused ? "paused" : "running") \(pose.pid) -")
            usage[id] = pose.usage.last
            history[id] = pose.usage
            since[id] = pose.since
        }
        pictures[id] = pose.picture
        consoles[id] = pose.console
        snapshots[id] = pose.snapshots
        snapshotSizes[id] = pose.snapshotSizes
        snapshotPictures[id] = pose.snapshotPictures
        posedAddresses[id] = pose.address
        activity[id] = pose.activity
        if pose.suspending { suspending.insert(id) }
    }
}
