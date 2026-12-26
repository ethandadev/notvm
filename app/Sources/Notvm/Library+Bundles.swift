import Foundation

/// Bringing a machine over from UTM or Parallels. The original is only read, never moved.
extension Library {
    /// A new machine from a `.utm` or `.pvm`, with copies of its disks. Nil, with the reason shown, when it cannot be.
    func importBundle(_ bundle: URL) async -> UUID? {
        let message = String(localized: "Opening \(bundle.lastPathComponent)…")
        working.append(message)
        defer { finished(message) }
        let foreign: ForeignBundle
        do {
            foreign = try await Task.detached { try ForeignBundle.read(bundle) }.value
        } catch {
            problem = (error as? ForeignBundle.Refusal)?.message ?? error.localizedDescription
            return nil
        }
        var machine = Machine(name: foreign.name, system: foreign.system, disk: "")
        // The name goes on a command line, and comes from a file that is not to be believed.
        machine.name = machine.imported().name
        machine.cpus = min(max(foreign.cpus ?? Settings.newCPUs, 1), ProcessInfo.processInfo.processorCount)
        let memory = foreign.memoryMB.map { min($0, 1 << 24) / 1024 + ($0 % 1024 == 0 ? 0 : 1) }
        machine.memoryGB = min(max(memory ?? Settings.newMemory, 1), max(Machine.mostMemoryGB, 2))
        if foreign.system != .macos, let model = Settings.newModel { machine.identity = Identity(model: model) }
        switch foreign.network {
        case .usual, .bridged: break
        case .hostOnly: machine.reach = .hostOnly
        case .none: machine.offline = true
        }

        do {
            try FileManager.default.createDirectory(at: disks, withIntermediateDirectories: true)
        } catch {
            problem = String(localized: "Could not make the disk: \(error.localizedDescription)")
            return nil
        }
        let disk = disks.appendingPathComponent("\(machine.id.uuidString).img")
        var made = [disk.path]
        var whole = false
        // What there is of a copy that did not finish.
        defer { if !whole { for path in made { try? FileManager.default.removeItem(atPath: path) } } }
        var places = [disk]
        if foreign.disks.count > 1 {
            let second = freeDataDisk(for: machine.name, ending: "img")
            places.append(second)
            made.append(second.path)
            machine.secondDisk = second.path
        }
        for (source, place) in Swift.zip(foreign.disks, places) {
            guard await copy(source, to: place, mac: foreign.mac != nil) else { return nil }
        }
        if let mac = foreign.mac {
            made += Self.macFiles.map { disk.path + $0 }
            do {
                try FileManager.default.copyItem(at: mac.auxiliary, to: URL(fileURLWithPath: disk.path + ".aux"))
                try mac.hardwareModel.write(to: URL(fileURLWithPath: disk.path + ".hardware"))
                try mac.identifier.write(to: URL(fileURLWithPath: disk.path + ".machine"))
            } catch {
                problem = String(localized: "Could not copy the machine: \(error.localizedDescription)")
                return nil
            }
        }
        var left = foreign.left
        if let variables = foreign.variables {
            made.append(disk.path + ".nvram")
            if !(await carry(variables, to: disk.path + ".nvram")) { left.append(.firmware) }
        }
        machine.disk = disk.path
        // The system on it was made for a disk of this size.
        if foreign.system != .macos {
            machine.diskBytes = (try? disk.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(UInt64.init)
        }
        machine.name = unusedName(machine.name)
        let notes = left.map(Self.note)
        if !notes.isEmpty { machine.notes = notes.joined(separator: "\n") }
        machines.append(machine)
        save()
        whole = true
        if !notes.isEmpty {
            Notices.shared.post(
                String(localized: "Imported “\(machine.name)”. Its notes say what was left behind."),
                symbol: "info.circle")
        }
        return machine.id
    }

    private func copy(_ source: ForeignBundle.Disk, to place: URL, mac: Bool) async -> Bool {
        switch source {
        case .image(let image) where mac:
            // A macOS disk is raw, and on APFS this is a clone that takes no room.
            do {
                try await Task.detached { try FileManager.default.copyItem(at: image, to: place) }.value
            } catch {
                problem = String(localized: "Could not copy the machine: \(error.localizedDescription)")
                return false
            }
        case .image(let image):
            return await tool(["img", "import", image.path, place.path]) != nil
        case .parallels(let parallels):
            let volume = diskVolume
            let needed = volume.sparse ? parallels.held : parallels.size
            if let free = volume.free, needed + (1 << 30) > UInt64(max(0, free)) {
                problem = String(localized: """
                    The disk needs \((needed + (1 << 30) - 1) >> 30) GB on “\(volume.name)”, which has \
                    \(max(0, free >> 30)) GB free. Free up room.
                    """)
                return false
            }
            do {
                try await Task.detached { try parallels.write(to: place) }.value
            } catch {
                problem = String(localized: "Could not copy the machine: \(error.localizedDescription)")
                return false
            }
        }
        return true
    }

    /// Put the boot entries of `source` into notvm's variables at `place`. False if there was nothing to bring.
    private func carry(_ source: URL, to place: String) async -> Bool {
        var file = source
        // Some versions of UTM keep the variables as a qcow2 image.
        var staging: URL?
        defer { if let staging { try? FileManager.default.removeItem(at: staging) } }
        if Self.isForeign(source) || Self.isPacked(source) {
            let raw = disks.appendingPathComponent(".variables-\(UUID().uuidString).img")
            staging = raw
            guard await tool(["img", "import", source.path, raw.path], quietly: { _ in }) != nil else { return false }
            file = raw
        }
        guard let handle = try? FileHandle(forReadingFrom: file),
              let data = try? handle.read(upToCount: 1 << 20),
              let flash = ForeignVariables.carried(from: data) else { return false }
        return FileManager.default.createFile(atPath: place, contents: flash, attributes: [.posixPermissions: 0o600])
    }

    nonisolated static func note(_ left: ForeignBundle.Left) -> String {
        switch left {
        case .disks(let count, taken: 1):
            String(localized: "Disks not brought over: \(count). notvm takes one for a macOS machine.")
        case .disks(let count, _):
            String(localized: "Disks not brought over: \(count). notvm takes two.")
        case .bridged:
            String(localized: "It was on a bridged network. It now uses the usual one, as a bridge needs an administrator.")
        case .firmware:
            String(localized: "Its firmware's variables were not brought over. If it does not start, pick the boot file in the firmware's menu.")
        case .savedState:
            String(localized: "Its saved state was not brought over, so it starts as if its power had been cut.")
        }
    }
}
