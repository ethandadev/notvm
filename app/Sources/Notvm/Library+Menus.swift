import AppKit

/// What the menus and the sidebar do to a machine that the page of a machine does with a button of its own.
extension Library {
    /// Give a machine another name. A blank one, or the same one, changes nothing; says whether it was changed.
    @discardableResult
    func rename(_ id: UUID, to name: String) -> Bool {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, var machine = machines.first(where: { $0.id == id }), machine.name != name else { return false }
        machine.name = name
        update(machine)
        return true
    }
}
