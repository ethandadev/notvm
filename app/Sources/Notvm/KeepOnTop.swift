import SwiftUI

/// Keep on Top: the menu's item for a machine's own window, by itself so that only it is redrawn by what it reads.
struct KeepOnTopButton: View {
    let library: Library
    let machine: Machine?

    var body: some View {
        let ready = machine.map { library.running.contains($0.id) && $0.hasControls } ?? false
        let on = Binding(get: { machine.map { library.onTop.contains($0.id) } ?? false },
                         set: { _ in if let machine { library.toggleOnTop(machine.id) } })
        Toggle("Keep on Top", systemImage: "square.3.layers.3d.top.filled", isOn: on)
            .help("Keep the machine’s own window above all other windows")
            .disabled(!ready)
    }
}

extension PaletteCommand {
    /// The same in the command palette, for a running machine.
    @MainActor static func keepOnTop(_ machine: Machine, in library: Library) -> [PaletteCommand] {
        guard machine.hasControls else { return [] }
        let title = library.onTop.contains(machine.id)
            ? String(localized: "Stop Keeping \(machine.name) on Top")
            : String(localized: "Keep \(machine.name) on Top")
        return [PaletteCommand(id: "top \(machine.id)", title: title, symbol: "square.3.layers.3d.top.filled",
                               tags: machine.tags ?? []) { library.toggleOnTop(machine.id) }]
    }
}

extension Library {
    /// The process of each machine whose window is kept on top, so that the app opened again shows the tick.
    private var windowsOnTop: [String: Int] {
        get { UserDefaults.app.dictionary(forKey: "windowsOnTop") as? [String: Int] ?? [:] }
        set { UserDefaults.app.set(newValue, forKey: "windowsOnTop") }
    }

    /// The tick changes only once the machine has said "ok": one started by an older notvm cannot do this.
    @discardableResult
    func toggleOnTop(_ id: UUID) -> Task<Void, Never> {
        let on = !onTop.contains(id)
        return Task {
            guard await ask(on ? "on-top on" : "on-top off", of: id) else { return }
            if on {
                onTop.insert(id)
                // With no process known yet, the next answer asks again and keeps it.
                windowsOnTop[id.uuidString] = statuses[id].map { Int($0.pid) }
            } else {
                forgetWindow(of: id)
            }
        }
    }

    /// A machine was found running, in the process `pid`, or runs on in another than before, as after a reset.
    func noteWindow(of id: UUID, pid: Int32) {
        if windowsOnTop[id.uuidString] == Int(pid) {
            onTop.insert(id)
        } else if onTop.contains(id), let disk = machines.first(where: { $0.id == id })?.disk {
            // The new window does not know. Asked without a word: nobody did anything just now.
            windowsOnTop[id.uuidString] = Int(pid)
            Task {
                if await control(disk, "on-top on", 2000) != "ok" { forgetWindow(of: id) }
            }
        } else {
            windowsOnTop[id.uuidString] = nil
        }
    }

    /// The machine has stopped.
    func forgetWindow(of id: UUID) {
        onTop.remove(id)
        windowsOnTop[id.uuidString] = nil
    }
}
