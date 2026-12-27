import AppKit
import UserNotifications

/// What a notification can do about the machine it speaks of.
enum NotificationRoute {
    /// The key under which a notification carries the id of its machine.
    static let machineKey = "machine"
    /// The notification about the machines Suspend All left running.
    static let suspendAllID = "suspend-all"

    /// Whether the notification posted under `id` is shown though the app is the one in front, which the system does
    /// not do unless told. These are posted only when the window is not on the screen to say it.
    static func shownInFront(_ id: String) -> Bool {
        id == suspendAllID || [".snapshot", ".shutdown", ".stuck", ".graphics", ".room", ".lowroom"].contains { id.hasSuffix($0) }
    }

    enum Action: String { case start, resume, suspend, showWindow, keepRunning, unpause, storage }

    /// What kind of news a notification is, which decides its buttons.
    enum Category: String, CaseIterable {
        case stopped, suspended, quiet, shutdown, room, lowroom

        var actions: [Action] {
            switch self {
            case .stopped: [.start]
            case .suspended: [.resume]
            case .quiet: [.suspend, .showWindow]
            case .shutdown: [.keepRunning]
            case .room: [.unpause, .storage]
            case .lowroom: [.storage]
            }
        }
    }

    /// What is done with an answer to a notification.
    enum Step: Equatable {
        /// The machine's page, in the main window.
        case page(UUID)
        /// The main window, for news that is of no one machine.
        case mainWindow
        case start(UUID), suspend(UUID), machineWindow(UUID), keepRunning(UUID), unpause(UUID), storage
        case nothing
    }

    /// The machine and kind of the notification posted under `id`: the machine's id, alone for one that stopped, or
    /// with what happened after a dot.
    static func subject(of id: String) -> (machine: UUID?, category: Category?) {
        let parts = id.split(separator: ".", maxSplits: 1).map(String.init)
        guard let first = parts.first, let machine = UUID(uuidString: first) else { return (nil, nil) }
        guard parts.count > 1 else { return (machine, .stopped) }
        return (machine, ["suspend": .suspended, "quiet": .quiet, "shutdown": .shutdown, "room": .room, "lowroom": .lowroom][parts[1]])
    }

    /// What to do when `action` is chosen on a notification about `machine`. A machine is looked at again as it is
    /// now: one that has gone, or that the button no longer fits, is left alone.
    @MainActor
    static func step(_ action: String, machine: UUID?, in library: Library) -> Step {
        let clicked = action == UNNotificationDefaultActionIdentifier
        guard let id = machine else { return clicked ? .mainWindow : .nothing }
        guard let machine = library.machines.first(where: { $0.id == id }) else { return .nothing }
        if clicked { return .page(id) }
        let state = MachineState(running: library.running.contains(id), paused: library.statuses[id]?.paused == true,
                                 suspended: library.isSuspended(machine), template: machine.template == true)
        let busy = library.busy.contains(id) || library.suspending.contains(id)
        func allowed(_ verb: MachineIntentRules.Verb) -> Bool {
            MachineIntentRules.refusal(verb, machine: machine, state: state, busy: busy) == nil
        }
        return switch Action(rawValue: action) {
        case .start: allowed(.start) ? .start(id) : .nothing
        case .resume: allowed(.resume) ? .start(id) : .nothing
        case .suspend: allowed(.suspend) ? .suspend(id) : .nothing
        case .showWindow: state == .running || state == .paused ? .machineWindow(id) : .page(id)
        case .keepRunning: .keepRunning(id)
        case .unpause: state == .paused ? .unpause(id) : .page(id)
        case .storage: .storage
        case nil: .nothing
        }
    }

    static func title(of action: Action) -> String {
        switch action {
        case .start: String(localized: "Start")
        case .resume: String(localized: "Resume")
        case .suspend: String(localized: "Suspend")
        case .showWindow: String(localized: "Show Window")
        case .keepRunning: String(localized: "Cancel")
        case .unpause: String(localized: "Resume")
        case .storage: String(localized: "Storage")
        }
    }

    static var categories: Set<UNNotificationCategory> {
        Set(Category.allCases.map { category in
            let actions = category.actions.map { action in
                // Suspending needs nothing on the screen; the others are to be seen.
                UNNotificationAction(identifier: action.rawValue, title: title(of: action),
                                     options: action == .suspend || action == .keepRunning ? [] : [.foreground])
            }
            return UNNotificationCategory(identifier: category.rawValue, actions: actions, intentIdentifiers: [])
        })
    }

    /// The notification for `title` and `body`, with its machine and buttons read from `id`.
    static func content(title: String, body: String, id: String) -> UNMutableNotificationContent {
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        let (machine, category) = subject(of: id)
        if let machine { content.userInfo = [machineKey: machine.uuidString] }
        if let category { content.categoryIdentifier = category.rawValue }
        return content
    }
}

extension Library {
    /// Do what was chosen on a notification.
    func perform(_ step: NotificationRoute.Step) {
        func machine(_ id: UUID) -> Machine? { machines.first { $0.id == id } }
        func front() {
            showMainWindow?()
            NSApp?.activate()
        }
        switch step {
        case .page(let id):
            page = .machine(id)
            front()
        case .mainWindow: front()
        case .start(let id): machine(id).map { _ = start($0) }
        case .suspend(let id): suspend(id)
        case .machineWindow(let id): showWindow(of: id)
        case .keepRunning(let id): MenuBarWatch.shared.cancel(id)
        case .unpause(let id): togglePause(id)
        case .storage:
            showStorage?()
            NSApp?.activate()
        case .nothing: break
        }
    }
}

extension AppDelegate: UNUserNotificationCenterDelegate {
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                            withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void) {
        done(NotificationRoute.shownInFront(notification.request.identifier) ? [.banner, .list] : [])
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
                                            didReceive response: UNNotificationResponse,
                                            withCompletionHandler done: @escaping () -> Void) {
        let action = response.actionIdentifier
        let machine = (response.notification.request.content.userInfo[NotificationRoute.machineKey] as? String)
            .flatMap(UUID.init(uuidString:))
        // The system is told on the main thread, once it is done.
        Task { @MainActor in
            await self.answered(action, about: machine)
            done()
        }
    }

    /// A click on a notification can be what opens the app, which then has not yet seen which machines run.
    private func answered(_ action: String, about machine: UUID?) async {
        guard let library = library ?? Self.launching else { return }
        await library.looked()
        library.perform(NotificationRoute.step(action, machine: machine, in: library))
    }
}
