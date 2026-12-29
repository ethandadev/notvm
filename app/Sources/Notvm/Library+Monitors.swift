import Foundation

/// Which of a machine's monitors a command is for. Each has a window of its own, which is the engine's and not the
/// app's, so the app asks the machine which was last in front.
extension Library {
    /// The monitor, from 0, whose window was last in front; the first for a machine with one, which is not asked, and
    /// for one that cannot say.
    func frontMonitor(of machine: Machine) async -> Int {
        guard machine.monitorCount > 1,
              let answer = await control(machine.disk, "front-monitor", 1000) else { return 0 }
        return Self.monitor(fromFrontAnswer: answer)
    }

    /// From `front-monitor <number>`; the first for anything else, as an engine from before answers.
    nonisolated static func monitor(fromFrontAnswer answer: String) -> Int {
        let words = answer.split(separator: " ")
        guard words.count == 2, words[0] == "front-monitor", let number = Int(words[1]),
              (0..<Machine.mostMonitors).contains(number) else { return 0 }
        return number
    }

    /// The number a file or a notice gives `monitor`, as the window's title does, counted from 1. None for a machine
    /// with one, where nothing has to be told apart.
    nonisolated static func displayNumber(of monitor: Int, on machine: Machine) -> Int? {
        machine.monitorCount > 1 || monitor > 0 ? monitor + 1 : nil
    }

    /// The words that take a picture of `monitor` at full size. The first goes unnamed, as an engine from before expects.
    nonisolated static func screenshotRequest(of monitor: Int, to path: String) -> String {
        "screenshot \(monitor == 0 ? "" : "monitor=\(monitor) ")0 \(path)"
    }
}
