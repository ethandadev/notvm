import Foundation

/// The names a new machine is given before the person has typed one.
enum MachineNaming {
    /// `base` if no machine has it, otherwise `base 2`, `base 3` and so on up to the first that is free.
    static func defaultName(base: String, existing: [String]) -> String {
        let base = base.trimmingCharacters(in: .whitespaces)
        guard isTaken(base, in: existing) else { return base }
        var number = 2
        while isTaken("\(base) \(number)", in: existing) { number += 1 }
        return "\(base) \(number)"
    }

    /// What a machine made from the file `name` is called, before it is made unlike the others: the system's name for
    /// an installer notvm knows or a Windows or macOS image, and otherwise the file's own.
    static func base(forImage name: String) -> String {
        let known = Installer.all.first { installer in
            (try? Regex(installer.pattern)).map { name.wholeMatch(of: $0) != nil } ?? false
        }
        if let known { return known.shortName }
        switch Machine.System.guess(from: name) {
        case .windows:
            // Not an older Windows or a server, which the name would say and this would deny.
            if name.lowercased().firstMatch(of: #/win(dows)?[ _-]?((7|8|10)([^0-9]|$)|server|xp|vista)/#) == nil {
                return "Windows 11"
            }
        case .macos:
            if name.lowercased().hasSuffix(".ipsw") { return Installer.macos.shortName }
        case .linux, .custom:
            break
        }
        return (name as NSString).deletingPathExtension
    }

    /// Whether a machine is already called `name`, ignoring case and the spaces around it.
    static func isTaken(_ name: String, in existing: [String]) -> Bool {
        let wanted = name.trimmingCharacters(in: .whitespaces).lowercased()
        guard !wanted.isEmpty else { return false }
        return existing.contains { $0.trimmingCharacters(in: .whitespaces).lowercased() == wanted }
    }
}
