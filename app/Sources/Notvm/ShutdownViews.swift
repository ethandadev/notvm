import SwiftUI

extension ShutdownPlan.When {
    var choice: String {
        switch self {
        case .minutes(30): String(localized: "In 30 Minutes")
        case .minutes(60): String(localized: "In 1 Hour")
        case .minutes(120): String(localized: "In 2 Hours")
        case .minutes(let minutes): String(localized: "In \(minutes) Minutes")
        case .finished: String(localized: "When It Has Finished Working")
        }
    }
}

extension MenuBarWatch.Shown {
    /// What is planned, in a sentence.
    var words: String {
        guard let due else { return String(localized: "Shuts down when it has finished working.") }
        let time = due.formatted(date: .omitted, time: .shortened)
        return warned ? String(localized: "Shuts down in a minute, at \(time).")
            : String(localized: "Shuts down at \(time).")
    }
}

/// The choice of when to shut a running machine down, in a menu.
struct ShutdownLaterMenu: View {
    let library: Library
    let machine: Machine

    var body: some View {
        let watch = MenuBarWatch.shared
        let planned = watch.plans[machine.id]
        Menu {
            if let planned {
                Text(planned.words)
                Button("Cancel Shutting Down") { watch.cancel(machine.id) }
                Divider()
            }
            ForEach(ShutdownPlan.choices, id: \.self) { when in
                Button(when.choice) { watch.shutDownLater(machine.id, when, in: library) }
            }
        } label: {
            Label("Shut Down Later", systemImage: "timer")
        }
    }
}

/// On a machine's page, while it is to be shut down later: when, and a way to leave it running.
struct ShutdownLaterBanner: View {
    let machine: Machine

    var body: some View {
        if let planned = MenuBarWatch.shared.plans[machine.id] {
            HStack(spacing: Space.small) {
                Label(planned.words, systemImage: "timer")
                    .foregroundStyle(planned.warned ? AnyShapeStyle(.primary) : AnyShapeStyle(.secondary))
                Spacer()
                Button("Cancel") { MenuBarWatch.shared.cancel(machine.id) }
                    .help("Leaves the machine running")
            }
            .padding(.horizontal, Space.page)
            .padding(.bottom, Space.small)
        }
    }
}

/// At the top of the menu bar's menu, in the last minute: what is about to shut down, and a way to stop that.
struct ShutdownLaterWarnings: View {
    let library: Library

    var body: some View {
        let watch = MenuBarWatch.shared
        let warned = library.machines.filter { watch.plans[$0.id]?.warned == true }
        ForEach(warned) { machine in
            Button("Don’t Shut Down “\(machine.name)”") { watch.cancel(machine.id) }
        }
        if !warned.isEmpty { Divider() }
    }
}
