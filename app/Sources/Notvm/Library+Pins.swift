import Foundation

/// Favourites: machines the user pinned, which the sidebar, the overview and the menu bar list first.
extension Library {
    /// Pin a machine, or take the pin off. An unpinned machine has no flag at all, as one that was never pinned.
    func setPinned(_ id: UUID, _ pinned: Bool) {
        guard var machine = machines.first(where: { $0.id == id }) else { return }
        machine.pinned = pinned ? true : nil
        update(machine)
    }

    func togglePinned(_ id: UUID) {
        setPinned(id, machines.first { $0.id == id }?.pinned != true)
    }

    var pinnedMachines: [Machine] { machines.filter { $0.pinned == true } }

    /// The machines the sidebar lists under Machines, in the order of the library.
    var unpinnedMachines: [Machine] { machines.filter { $0.pinned != true } }

    /// Drag in the sidebar's list of unpinned machines: `from` and `to` are places in that list, which are turned into
    /// places in the library's own.
    func moveUnpinned(_ from: IndexSet, to: Int) {
        let others = unpinnedMachines.map(\.id)
        let places = machines.indices.filter { machines[$0].pinned != true }
        guard !places.isEmpty, from.allSatisfy(others.indices.contains) else { return }
        let target = to < places.count ? places[to] : places[places.count - 1] + 1
        move(IndexSet(from.map { places[$0] }), to: target)
    }

    /// Whether an unpinned machine has another to change places with: `step` is -1 for up and 1 for down.
    func canMove(_ id: UUID, by step: Int) -> Bool {
        let others = unpinnedMachines.map(\.id)
        guard let place = others.firstIndex(of: id) else { return false }
        return others.indices.contains(place + step)
    }

    /// Move an unpinned machine one place in the sidebar, as dragging it does.
    func move(_ id: UUID, by step: Int) {
        guard canMove(id, by: step), let place = unpinnedMachines.firstIndex(where: { $0.id == id }) else { return }
        // A place to move to is counted with the machine still in its old one, so one down is two along.
        moveUnpinned(IndexSet(integer: place), to: step < 0 ? place - 1 : place + 2)
    }
}
