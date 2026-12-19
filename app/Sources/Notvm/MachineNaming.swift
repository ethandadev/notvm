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

    /// Whether a machine is already called `name`, ignoring case and the spaces around it.
    static func isTaken(_ name: String, in existing: [String]) -> Bool {
        let wanted = name.trimmingCharacters(in: .whitespaces).lowercased()
        guard !wanted.isEmpty else { return false }
        return existing.contains { $0.trimmingCharacters(in: .whitespaces).lowercased() == wanted }
    }
}
