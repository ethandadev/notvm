import Foundation

/// A `notvm://` address that does something to a machine: `notvm://start/Debian`, `stop`, `pause`, `resume`, `show`, `screenshot`.
/// Shortcuts, scripts and launchers can open one with `open`.
struct MachineLink: Equatable {
    enum Verb: String { case start, stop, pause, resume, show, screenshot }
    var verb: Verb
    var machine: String

    init?(_ url: URL) {
        guard url.scheme == "notvm", let host = url.host, let verb = Verb(rawValue: host) else { return nil }
        // Split before it is decoded, and decoded once: a name may hold a "/" or a "%" of its own.
        let name = url.path(percentEncoded: true).split(separator: "/", maxSplits: 1).first
            .map(String.init)?.removingPercentEncoding
        guard let name, !name.isEmpty else { return nil }
        self.verb = verb
        self.machine = name
    }

    /// Whether the person is asked first. Any web page can open an address, so while links are not allowed to control
    /// machines, every one but the one that only shows a machine's page is asked about.
    func needsConfirmation(linksAllowed: Bool) -> Bool { !linksAllowed && verb != .show }

    /// What the question says the link would do.
    var sentence: String {
        switch verb {
        case .start: String(localized: "start the machine “\(machine)”")
        case .stop: String(localized: "shut down the machine “\(machine)”")
        case .pause: String(localized: "pause the machine “\(machine)”")
        case .resume: String(localized: "resume the machine “\(machine)”")
        case .screenshot: String(localized: "save a picture of the screen of “\(machine)”")
        case .show: String(localized: "show the machine “\(machine)”")
        }
    }
}
