import Foundation

/// A `notvm://` address that does something to a machine: `notvm://start/Debian`, `stop`, `pause`, `resume`, `show`, `screenshot`.
/// Shortcuts, scripts and launchers can open one with `open`.
struct MachineLink: Equatable {
    enum Verb: String { case start, stop, pause, resume, show, screenshot }
    var verb: Verb
    var machine: String

    init?(_ url: URL) {
        guard url.scheme == "notvm", let host = url.host, let verb = Verb(rawValue: host) else { return nil }
        let name = url.path.split(separator: "/", maxSplits: 1).first.map(String.init)?.removingPercentEncoding
        guard let name, !name.isEmpty else { return nil }
        self.verb = verb
        self.machine = name
    }
}
