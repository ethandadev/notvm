import SwiftUI

/// Start again what was running: as notvm quits it notes which machines were running, and as it next opens it starts or
/// resumes those. Off until turned on. A machine's own "Start when notvm opens" starts it every time; this is only for
/// what one quit took up.
struct RunningAtQuit: Codable, Equatable {
    var machines: [UUID]
    /// They were left running, so that only a restart of the Mac has ended them since.
    var left: Bool
    var quit: Date
}

extension Library {
    private var runningAtQuitFile: URL { folder.appendingPathComponent("running-at-quit.json") }

    /// Note what was running as notvm quits, or that nothing was. One that stopped with an error is left out.
    func noteRunningAtQuit(_ ids: Set<UUID>, left: Bool = false, now: Date = .now) {
        let noted = machines.filter {
            ids.contains($0.id) && !stoppedWithError.contains($0.id) && !$0.isThrowaway && $0.template != true
        }.map(\.id)
        guard UserDefaults.app.bool(forKey: Settings.startAgain), !noted.isEmpty,
              let data = try? JSONEncoder().encode(RunningAtQuit(machines: noted, left: left, quit: now)) else {
            try? FileManager.default.removeItem(at: runningAtQuitFile)
            return
        }
        try? data.write(to: runningAtQuitFile, options: .atomic)
    }

    /// Start or resume what the last quit noted, once: the note is gone afterwards, so that one from long ago is never
    /// acted on. One that is running already is left as it is.
    func startWhatWasRunning(booted: Date = Library.bootTime) {
        guard let data = try? Data(contentsOf: runningAtQuitFile) else { return }
        try? FileManager.default.removeItem(at: runningAtQuitFile)
        guard UserDefaults.app.bool(forKey: Settings.startAgain),
              let noted = try? JSONDecoder().decode(RunningAtQuit.self, from: data) else { return }
        // One left running that is off, with the Mac up all along, was turned off, or failed, by itself.
        if noted.left, booted < noted.quit { return }
        for machine in machines where noted.machines.contains(machine.id) && !running.contains(machine.id) {
            // One that starts with notvm has been tried already, and has said why if it could not be.
            if machine.template != true, machine.startWithApp != true { start(machine, unattended: true) }
        }
    }

    /// When the Mac was started. The distant past where it cannot be told, which starts nothing that was left running.
    nonisolated static var bootTime: Date {
        var time = timeval()
        var size = MemoryLayout<timeval>.size
        guard sysctlbyname("kern.boottime", &time, &size, nil, 0) == 0 else { return .distantPast }
        return Date(timeIntervalSince1970: TimeInterval(time.tv_sec))
    }
}

/// The switch, in Settings.
struct StartAgainToggle: View {
    @AppStorage(Settings.startAgain) private var startAgain = false

    var body: some View {
        Toggle(isOn: $startAgain) {
            Text("Start again what was running when you quit")
            Text("When notvm next opens, it starts or resumes the machines that were running when you quit it.")
        }
    }
}
