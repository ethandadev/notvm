import AppIntents
import Foundation

/// What can be asked of a machine from Shortcuts, Spotlight and Siri, and what stands in the way. Pure, so that it can be
/// tested without the app: the intents below only look the machine up and say the words.
enum MachineIntentRules {
    enum Verb: Equatable { case start, shutDown, suspend, resume, snapshot }

    enum Refusal: Error, Equatable {
        case alreadyRunning, notRunning, notSuspended, isTemplate, busy, cannotSuspend, mustBeOff
    }

    /// Why the verb cannot be done to a machine in this state, or nil when it can.
    static func refusal(_ verb: Verb, machine: Machine, state: MachineState, busy: Bool) -> Refusal? {
        if busy { return .busy }
        switch verb {
        case .start:
            if machine.template == true { return .isTemplate }
            return state == .running || state == .paused ? .alreadyRunning : nil
        case .resume:
            if machine.template == true { return .isTemplate }
            if state == .running || state == .paused { return .alreadyRunning }
            return state == .suspended ? nil : .notSuspended
        case .shutDown:
            return state == .running || state == .paused ? nil : .notRunning
        case .suspend:
            guard state == .running || state == .paused else { return .notRunning }
            return machine.hasControls && machine.disposable != true ? nil : .cannotSuspend
        case .snapshot:
            if machine.template == true { return nil }
            return state == .running || state == .paused ? .mustBeOff : nil
        }
    }

    /// The machines a typed name could mean: those named exactly, else those whose name starts with it, else those that
    /// hold it. Capitals and accents do not matter.
    static func matching(_ text: String, in machines: [Machine]) -> [Machine] {
        let wanted = fold(text)
        guard !wanted.isEmpty else { return machines }
        let named = machines.filter { fold($0.name) == wanted }
        if !named.isEmpty { return named }
        let starting = machines.filter { fold($0.name).hasPrefix(wanted) }
        if !starting.isEmpty { return starting }
        return machines.filter { fold($0.name).contains(wanted) }
    }

    private static func fold(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
            .folding(options: [.caseInsensitive, .diacriticInsensitive], locale: .current)
    }
}

/// What a shortcut says when it cannot do what it was asked.
enum NotvmIntentError: Error, CustomLocalizedStringResourceConvertible {
    case appNotOpen
    case noMachine(String)
    case refused(MachineIntentRules.Refusal, name: String)
    /// The app tried and could not, and said this.
    case failed(String)

    var localizedStringResource: LocalizedStringResource {
        switch self {
        case .appNotOpen:
            "notvm is not open. Open notvm, then run this shortcut again."
        case .noMachine(let name):
            "There is no machine called “\(name)” in notvm."
        case .failed(let why):
            "\(why)"
        case .refused(let why, let name):
            switch why {
            case .alreadyRunning: "“\(name)” is already running."
            case .notRunning: "“\(name)” is not running."
            case .notSuspended: "“\(name)” is not suspended. Use Start Machine instead."
            case .isTemplate: "“\(name)” is a template. Make a new machine from it in notvm."
            case .busy: "notvm is busy with the disk of “\(name)”. Try again in a moment."
            case .cannotSuspend: "“\(name)” cannot be suspended. Shut it down instead."
            case .mustBeOff: "“\(name)” is running. Shut it down or suspend it first, then take the snapshot."
            }
        }
    }
}

/// A machine, as Shortcuts shows it. The list is the app's own, read while the app is open.
struct MachineEntity: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Machine"
    static let defaultQuery = MachineQuery()

    let id: UUID
    let name: String

    var displayRepresentation: DisplayRepresentation { DisplayRepresentation(title: "\(name)") }

    init(_ machine: Machine) { (id, name) = (machine.id, machine.name) }
}

struct MachineQuery: EntityStringQuery {
    @MainActor
    func entities(for identifiers: [UUID]) async throws -> [MachineEntity] {
        let library = try IntentLibrary.open()
        return identifiers.compactMap { id in library.machines.first { $0.id == id }.map(MachineEntity.init) }
    }

    @MainActor
    func entities(matching string: String) async throws -> [MachineEntity] {
        let library = try IntentLibrary.open()
        return MachineIntentRules.matching(string, in: library.machines).map(MachineEntity.init)
    }

    @MainActor
    func suggestedEntities() async throws -> [MachineEntity] {
        try IntentLibrary.open().machines.map(MachineEntity.init)
    }
}

/// The app's library, for the intents. They run inside the app, so there is one only while it is open.
enum IntentLibrary {
    @MainActor
    static func open() throws -> Library {
        guard let library = AppDelegate.launching else { throw NotvmIntentError.appNotOpen }
        return library
    }

    /// The library, the machine, and its state, with the verb checked against it.
    @MainActor
    static func prepare(_ verb: MachineIntentRules.Verb, _ entity: MachineEntity) throws -> (Library, Machine) {
        let library = try open()
        guard let machine = library.machines.first(where: { $0.id == entity.id }) else {
            throw NotvmIntentError.noMachine(entity.name)
        }
        let state = MachineState(running: library.running.contains(machine.id),
                                 paused: library.statuses[machine.id]?.paused == true,
                                 suspended: library.isSuspended(machine), template: machine.template == true)
        if let why = MachineIntentRules.refusal(verb, machine: machine, state: state, busy: library.busy.contains(machine.id)) {
            throw NotvmIntentError.refused(why, name: machine.name)
        }
        return (library, machine)
    }

    /// Start the machine, or throw with what the app says of why not.
    @MainActor
    static func start(_ machine: Machine, in library: Library) throws {
        let before = library.problemsRaised
        guard library.start(machine, unattended: true) else { throw failure(of: machine, in: library, since: before) }
    }

    /// Take a snapshot of the machine, or throw with what the app says of why not.
    @MainActor
    static func snapshot(of machine: Machine, in library: Library) async throws {
        let before = library.problemsRaised
        guard await library.takeSnapshot(of: machine) else { throw failure(of: machine, in: library, since: before) }
    }

    /// What was said since `before`. With nothing said, the call found the disk taken.
    @MainActor
    private static func failure(of machine: Machine, in library: Library, since before: Int) -> NotvmIntentError {
        guard library.problemsRaised != before, let why = library.problem else {
            return .refused(.busy, name: machine.name)
        }
        return .failed(why)
    }
}

struct StartMachineIntent: AppIntent {
    static let title: LocalizedStringResource = "Start Machine"
    static let description = IntentDescription("Starts a notvm machine.")

    @Parameter(title: "Machine") var machine: MachineEntity

    static var parameterSummary: some ParameterSummary { Summary("Start \(\.$machine)") }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let (library, found) = try IntentLibrary.prepare(.start, machine)
        try IntentLibrary.start(found, in: library)
        return .result(dialog: "Starting “\(found.name)”.")
    }
}

struct ResumeMachineIntent: AppIntent {
    static let title: LocalizedStringResource = "Resume Machine"
    static let description = IntentDescription("Carries on a suspended notvm machine where it left off.")

    @Parameter(title: "Machine") var machine: MachineEntity

    static var parameterSummary: some ParameterSummary { Summary("Resume \(\.$machine)") }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let (library, found) = try IntentLibrary.prepare(.resume, machine)
        try IntentLibrary.start(found, in: library)
        return .result(dialog: "Resuming “\(found.name)”.")
    }
}

struct ShutDownMachineIntent: AppIntent {
    static let title: LocalizedStringResource = "Shut Down Machine"
    static let description = IntentDescription("Asks a running notvm machine to shut down, as its power button does.")

    @Parameter(title: "Machine") var machine: MachineEntity

    static var parameterSummary: some ParameterSummary { Summary("Shut down \(\.$machine)") }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let (library, found) = try IntentLibrary.prepare(.shutDown, machine)
        library.shutDown(found.id)
        return .result(dialog: "Shutting down “\(found.name)”.")
    }
}

struct SuspendMachineIntent: AppIntent {
    static let title: LocalizedStringResource = "Suspend Machine"
    static let description = IntentDescription("Saves a running notvm machine beside its disk, so that it can carry on later.")

    @Parameter(title: "Machine") var machine: MachineEntity

    static var parameterSummary: some ParameterSummary { Summary("Suspend \(\.$machine)") }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let (library, found) = try IntentLibrary.prepare(.suspend, machine)
        library.suspend(found.id)
        return .result(dialog: "Suspending “\(found.name)”.")
    }
}

struct TakeSnapshotIntent: AppIntent {
    static let title: LocalizedStringResource = "Take Snapshot"
    static let description = IntentDescription("Takes a snapshot of a notvm machine that is off, named for the time.")

    @Parameter(title: "Machine") var machine: MachineEntity

    static var parameterSummary: some ParameterSummary { Summary("Take a snapshot of \(\.$machine)") }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let (library, found) = try IntentLibrary.prepare(.snapshot, machine)
        try await IntentLibrary.snapshot(of: found, in: library)
        return .result(dialog: "Took a snapshot of “\(found.name)”.")
    }
}

/// The phrases that Spotlight and Siri know without the user making a shortcut. They only reach the intents when the
/// app is built with App Intents metadata, which a plain Swift package does not produce: see docs/app-extras.md.
struct NotvmShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: StartMachineIntent(), phrases: [
            "Start \(\.$machine) in \(.applicationName)",
            "Start a machine in \(.applicationName)",
        ], shortTitle: "Start Machine", systemImageName: "play.fill")
        AppShortcut(intent: ShutDownMachineIntent(), phrases: [
            "Shut down \(\.$machine) in \(.applicationName)",
        ], shortTitle: "Shut Down Machine", systemImageName: "power")
        AppShortcut(intent: SuspendMachineIntent(), phrases: [
            "Suspend \(\.$machine) in \(.applicationName)",
        ], shortTitle: "Suspend Machine", systemImageName: "moon.zzz.fill")
        AppShortcut(intent: ResumeMachineIntent(), phrases: [
            "Resume \(\.$machine) in \(.applicationName)",
        ], shortTitle: "Resume Machine", systemImageName: "playpause.fill")
        AppShortcut(intent: TakeSnapshotIntent(), phrases: [
            "Take a snapshot of \(\.$machine) in \(.applicationName)",
        ], shortTitle: "Take Snapshot", systemImageName: "camera.fill")
    }
}
