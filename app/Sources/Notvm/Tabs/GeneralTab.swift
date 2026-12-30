import SwiftUI

/// The General part of a machine's page.
extension MachineView {
    @ViewBuilder var general: some View {
        ChecklistSection(machine: machine) { step in
            if step == .snapshot { tab = .snapshots }
        }
        VolumeSection(machine: machine.id)
        UsedTimeSection(machine: machine)
        Section("Identity") {
            TextField("Name", text: $machine.name)
            // Under the field as it is typed, where a notice for each letter would not do.
            if MachineNaming.isTaken(machine.name, in: library.machines.filter { $0.id != machine.id }.map(\.name)) {
                Label("Another machine is also called “\(machine.name)”.", systemImage: "exclamationmark.triangle")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            LookPicker(machine: $machine)
            Picker("System", selection: $machine.system) {
                ForEach(Machine.System.allCases) { Text($0.rawValue).tag($0) }
            }
            .disabled(frozen)
            tagsRow
            TextField("Notes", text: notes, prompt: Text("Anything worth remembering about this machine"),
                      axis: .vertical)
                .lineLimit(1...6)
        }
        Section {
            LabeledContent("Disk") {
                HStack(spacing: Space.small) {
                    Text(machine.disk).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                    Button {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(machine.disk, forType: .string)
                        copiedPath = true
                        // The tick is all that shows it, which is not heard.
                        AccessibilityNotification.Announcement(String(localized: "Copied")).post()
                    } label: {
                        Image(systemName: copiedPath ? "checkmark" : "doc.on.doc").frame(width: 20, height: 20)
                            .contentShape(.rect)
                            .contentTransition(.symbolEffect(.replace))
                    }
                    .buttonStyle(.borderless)
                    .help("Copy the disk’s path")
                    .accessibilityLabel(copiedPath ? "Copied" : "Copy the disk’s path")
                    .task(id: copiedPath) {
                        guard copiedPath else { return }
                        try? await Task.sleep(for: .seconds(1.5))
                        copiedPath = false
                    }
                    Button { reveal(URL(fileURLWithPath: machine.disk)) } label: {
                        Image(systemName: "folder").frame(width: 20, height: 20).contentShape(.rect)
                    }
                    .buttonStyle(.borderless)
                    .help("Show the disk in Finder")
                    .accessibilityLabel("Show the disk in Finder")
                }
            }
            // For the "Disk usage" section below, which is not there until they are known.
            .task(id: machine.id) { await library.loadSnapshots(machine) }
            if let space = DiskSpace(machine.disk) {
                LabeledContent("Space", value: space.label)
                    .id(Self.diskRow)
                if !running, !suspended {
                    let size = biggerDisk == 0 ? Int(space.size >> 30) : biggerDisk
                    ValueStepper(title: "Make the disk bigger", shown: "\(size) GB",
                                 value: Binding(get: { size }, set: { biggerDisk = $0 }),
                                 range: 1...4096, step: 16)
                    if biggerDisk > Int(space.size >> 30) {
                        Button("Grow to \(biggerDisk) GB…") { growing = true }
                            .confirmationDialog("Make the disk \(biggerDisk) GB?", isPresented: $growing) {
                                Button("Grow") {
                                    let size = biggerDisk
                                    Task { await library.growSafely(machine, toGigabytes: size) }
                                    biggerDisk = 0
                                }
                            } message: {
                                Text("A disk cannot be made smaller again.")
                            }
                        Text("Then tell the system inside to use the room (for example with its disk tool).")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            if library.canEjectSticks(machine.id) {
                LabeledContent("USB sticks of files") {
                    Button("Eject USB Sticks") { Task { await library.ejectSticks(machine.id) } }
                        .help(Library.ejectHelp)
                }
            }
            if machine.canForwardPorts { PortsRow(machine: $machine, running: running, frozen: frozen) }
            if running, machine.hasControls, machine.hasNetwork { GuestAddressRow(disk: machine.disk) }
        } header: {
            Text("Storage and access")
        }
        DrivesSection(machine: machine)
        Section {
            Toggle("Start when notvm opens", isOn: flag(\.startWithApp))
                .disabled(machine.template == true)
            quietSettings
            Toggle("Use as a template", isOn: flag(\.template))
                .disabled(running)
            if machine.template == true {
                Text("A template is not started. Use New Machine from Template to make copies; they take no extra room until they change.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        } header: {
            Text("Startup and idle")
        } footer: {
            Text("Nothing here changes what is inside the machine.")
        }
        if machine.hasControls { DiskUsageSection(machine: machine) }
        extras
        Section {
            HStack {
                Button(machine.template == true ? "New Machine from Template" : "Duplicate",
                       systemImage: "plus.square.on.square") {
                    Task { await library.duplicateAnnounced(machine) }
                }
                .disabled(running || library.busy.contains(machine.id))
                Button("Export…", systemImage: "square.and.arrow.up") { library.exportWithPanel(machine) }
                    .disabled(running || library.busy.contains(machine.id))
                    .help("Save the machine as one file, which notvm on another Mac can open")
            }
        } header: {
            Text("Copy and share")
        } footer: {
            if running { Text("Shut the machine down first.") }
        }
        // Apart from the rest, so that it is not reached for by mistake.
        Section {
            Button("Remove…", role: .destructive) { library.removing = machine }
                .disabled(running || library.busy.contains(machine.id))
        } footer: {
            Text("Asks you to confirm first.")
        }
    }

    /// What the machine is given from outside: images, folders, devices and how its disk behaves.
    @ViewBuilder private var extras: some View {
        Section {
            attachment("Installer image", path: machine.installer, choose: .installer, removal: "Eject") {
                machine.installer = nil
            }
            if machine.system != .macos {
                attachment("Second disk", path: machine.secondDisk, choose: .secondDisk, removal: "Detach") {
                    machine.secondDisk = nil
                }
                if let why = Library.whyNeverSaved(machine) {
                    Text(why).font(.caption).foregroundStyle(.secondary)
                }
                let others = library.alsoUsingSecondDisk(of: machine)
                if !others.isEmpty {
                    let names = others.map { "“\($0.name)”" }.formatted(.list(type: .and))
                    Text("This second disk is also used by \(names).").font(.caption).foregroundStyle(.secondary)
                }
                if machine.secondDisk == nil {
                    Group {
                        Button("Make a new 64 GB second disk") { library.addSecondDisk(to: machine, gigabytes: 64) }
                        Button("Make a new encrypted 64 GB second disk…") {
                            library.addEncryptedSecondDisk(to: machine, gigabytes: 64)
                        }
                    }
                    .disabled(running || library.busy.contains(machine.id))
                } else if machine.disposable == true {
                    Text("Left out while changes are thrown away.").font(.caption).foregroundStyle(.secondary)
                }
            }
            attachment("Shared folder", path: machine.share, choose: .share, removal: "Stop Sharing") {
                machine.share = nil
            }
            if machine.share != nil {
                Toggle("The machine may change the folder", isOn: flag(\.shareWritable))
                shareHelp
            }
            // A Mac machine's network is Apple's, where notvm has nothing to answer with.
            if machine.system != .macos {
                Toggle("Share the clipboard and files", isOn: flag(\.helper))
                if machine.helper == true { helperHelp }
                Toggle("Offer this Mac’s printers", isOn: flag(\.printing))
                if machine.printing == true {
                    Text(printerHelp).font(.caption).textSelection(.enabled)
                    Toggle("Open printed documents in Preview", isOn: flag(\.printingOpens))
                    Text("Printed documents are saved in Documents ▸ notvm Prints. Opening one hands a file the machine made to this Mac’s PDF and image code, so it is off unless you turn it on.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            if machine.hasUSB {
                Picker("USB device from this Mac", selection: $machine.advanced.usbDevice) {
                    Text("None").tag("")
                    ForEach(plugged) { Text($0.name).tag($0.id) }
                    // Chosen, and not plugged in just now.
                    if !machine.advanced.usbDevice.isEmpty,
                       !plugged.contains(where: { $0.id == machine.advanced.usbDevice }) {
                        Text("\(machine.advanced.usbDevice) (not plugged in)").tag(machine.advanced.usbDevice)
                    }
                }
                .task { plugged = await library.usbDevices() }
                .help("The machine takes the device over while it runs: a security key, a serial adapter, or a Bluetooth or Wi-Fi stick plugged into the Mac. The Mac’s own Wi-Fi and Bluetooth cannot be handed over. macOS keeps some devices for itself.")
            }
        } header: {
            Text("Extras")
        }
        .disabled(frozen)
        if machine.system != .macos {
            Section {
                Toggle("Discard changes when it shuts down", isOn: flag(\.disposable))
                if machine.isThrowaway {
                    Text("Made to try an image: deleted, disk and all, when it powers off. Turning this off keeps the machine, but not what was done before its next start.")
                        .font(.caption).foregroundStyle(.secondary)
                } else if machine.disposable == true {
                    Text("Anything done in the machine is lost when it powers off. The disk stays as it was before it started.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            } header: {
                Text("Disk behavior")
            } footer: {
                if machine.disposable != true {
                    Text("Off, everything done in the machine is kept on its disk.")
                }
            }
            .disabled(frozen)
        }
    }

    /// The machine's own labels, as chips that can be taken off, and a field to add one: Return or a comma ends it.
    private var tagsRow: some View {
        LabeledContent("Tags") {
            VStack(alignment: .trailing, spacing: Space.small) {
                if let tags = machine.tags, !tags.isEmpty {
                    Flow(spacing: Space.small, alignment: .trailing) {
                        ForEach(tags, id: \.self) { tag in
                            HStack(spacing: 0) {
                                Text(tag)
                                Button {
                                    machine.tags = Machine.removing(tag: tag, from: machine.tags)
                                } label: {
                                    Image(systemName: "xmark").font(.caption2.weight(.bold))
                                        .frame(width: 20, height: 20)
                                        .contentShape(.rect)
                                }
                                .buttonStyle(.borderless)
                                .accessibilityLabel("Remove the tag \(tag)")
                            }
                            .font(.callout)
                            // Little on the cross's side: its own square is the room there.
                            .padding(.leading, 8)
                            .padding(.trailing, 2)
                            .padding(.vertical, 1)
                            .background(.quaternary.opacity(0.6), in: .capsule)
                            .contrastEdge(Capsule(style: .circular))
                        }
                    }
                }
                TextField("Add a tag", text: $newTag, prompt: Text("Add a tag"))
                    .labelsHidden()
                    .multilineTextAlignment(.trailing)
                    .onSubmit { addTags() }
                    .onChange(of: newTag) { _, typed in if typed.contains(",") { addTags() } }
                    .help("Your own labels for the machine, such as work or testing. Press Return or type a comma to add one.")
            }
        }
    }

    private func addTags() {
        machine.tags = Machine.adding(tags: newTag, to: machine.tags)
        newTag = ""
    }

    /// How to open the shared folder from inside the machine.
    @ViewBuilder private var shareHelp: some View {
        if machine.system == .macos {
            Text("In the machine, open “My Shared Files” in Finder.")
                .font(.caption).foregroundStyle(.secondary)
        } else if !machine.hasNetwork {
            Text(machine.reach == .machines && machine.isConnected
                 ? "The folder is shared over the usual network, which a machine on the private one is not on."
                 : "The folder is shared over the network, which this machine has none of.")
                .font(.caption).foregroundStyle(.secondary)
        } else {
            let address = machine.shareAddress ?? "http://, then the router’s address as the machine shows it"
            VStack(alignment: .leading, spacing: 4) {
                Text("In the machine, open \(address)").textSelection(.enabled)
                Text("Windows: in File Explorer, “Map network drive”. Linux: “dav://” in place of “http://” in the file manager. macOS: Finder, “Connect to Server”.")
                    .foregroundStyle(.secondary)
            }
            .font(.caption)
        }
    }

    /// What to run inside the machine for the clipboard and files.
    @ViewBuilder private var helperHelp: some View {
        if !machine.hasNetwork {
            Text(machine.reach == .machines && machine.isConnected
                 ? "The clipboard and files are shared over the usual network, which a machine on the private one is not on."
                 : "The clipboard and files are shared over the network, which this machine has none of.")
                .font(.caption).foregroundStyle(.secondary)
        } else {
            VStack(alignment: .leading, spacing: 4) {
                if machine.hidden {
                    Text("Start the machine, then run the command the Console tab shows.")
                } else {
                    HelperCommands(machine: machine)
                }
                Text("Drop files on this machine’s page in notvm to send them. Put files in its “To Mac” folder to get them in Downloads.")
                    Text("While it is on, anything in the machine can read what you copy on this Mac and add files to Downloads.")
                    .foregroundStyle(.secondary)
            }
            .font(.caption)
        }
    }

    /// Where the machine adds the printer. A hidden one is on a network of its own.
    private var printerHelp: String {
        if !machine.hasNetwork {
            return machine.reach == .machines && machine.isConnected
                ? "Printing goes over the usual network, which a machine on the private one is not on."
                : "Printing goes over the network, which this machine has none of."
        }
        if machine.hidden { return "Start the machine, then add the printer at the address the Console tab shows." }
        return "In the machine, add a network printer at ipp://10.0.2.2:631/ipp/print"
    }

    /// A notification when the machine goes quiet, and suspending it by itself. Both off until asked for; the Mac only
    /// looks at the machine's processor time and window.
    @ViewBuilder private var quietSettings: some View {
        Toggle("Tell me when it finishes working", isOn: Binding(
            get: { machine.notifyWhenQuiet != nil },
            set: { machine.notifyWhenQuiet = $0 ? (machine.notifyWhenQuiet ?? 5) : nil }
        ))
        if let minutes = machine.notifyWhenQuiet {
            ValueStepper(title: "After idle for", shown: String(localized: "\(minutes) min"),
                         value: Binding(get: { minutes }, set: { machine.notifyWhenQuiet = $0 }), range: 1...120)
            Text("A notification while the machine keeps running, once it has been busy and then idle for this long, such as when an install finishes. It goes by the processor time alone, so a machine that waits on the network can look idle.")
                .font(.caption).foregroundStyle(.secondary)
        }
        if machine.hasControls {
            Picker("Suspend by itself", selection: Binding(
                get: { machine.autoSuspend?.when },
                set: { machine.autoSuspend = $0.map { Machine.AutoSuspend(when: $0, minutes: machine.autoSuspend?.minutes ?? 15) } }
            )) {
                Text("Never").tag(Machine.AutoSuspend.When?.none)
                Text("When idle").tag(Machine.AutoSuspend.When?.some(.idle))
                Text("When its window is out of sight").tag(Machine.AutoSuspend.When?.some(.unseen))
            }
            if let rule = machine.autoSuspend {
                ValueStepper(title: "After", shown: String(localized: "\(rule.minutes) min"),
                             value: Binding(get: { rule.minutes }, set: { machine.autoSuspend?.minutes = $0 }),
                             range: Machine.AutoSuspend.minutesRange)
                Text(rule.when == .idle
                     ? "Suspends the machine when its processor time has stayed idle for this long, whether or not anyone is looking. Its work is kept, as with Suspend."
                     : "Suspends the machine when none of its windows has been on the screen (closed, minimized, hidden or on another desktop) for this long, however busy it is. A window the app cannot find never counts.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            macSuspendSettings
        }
    }

    /// Suspending because of the Mac: nobody has used it for a while, or its battery is low. Off until asked for.
    @ViewBuilder private var macSuspendSettings: some View {
        Toggle("Suspend when this Mac is idle", isOn: Binding(
            get: { machine.macSuspend?.idleMinutes != nil },
            set: { on in
                var rule = machine.macSuspend ?? MacSuspend()
                rule.idleMinutes = on ? (rule.idleMinutes ?? MacSuspend.usualIdle) : nil
                machine.macSuspend = rule.isOn ? rule : nil
            }))
        if let minutes = machine.macSuspend?.idleMinutes {
            ValueStepper(title: "After no keyboard or mouse use for", shown: String(localized: "\(minutes) min"),
                         value: Binding(get: { minutes }, set: { machine.macSuspend?.idleMinutes = $0 }),
                         range: MacSuspend.idleRange, step: 5)
        }
        Toggle("Suspend when the battery is low", isOn: Binding(
            get: { machine.macSuspend?.batteryBelow != nil },
            set: { on in
                var rule = machine.macSuspend ?? MacSuspend()
                rule.batteryBelow = on ? (rule.batteryBelow ?? MacSuspend.usualBattery) : nil
                machine.macSuspend = rule.isOn ? rule : nil
            }))
        if let level = machine.macSuspend?.batteryBelow {
            ValueStepper(title: "At or below", shown: "\(level)%",
                         value: Binding(get: { level }, set: { machine.macSuspend?.batteryBelow = $0 }),
                         range: MacSuspend.batteryRange, step: 5)
        }
        if machine.macSuspend?.isOn == true {
            Group {
                if machine.disposable == true {
                    Text("A machine that throws away its changes cannot be suspended, so these do nothing for this one.")
                } else {
                    Text("Looks only at the Mac’s idle time and battery, about every half minute while notvm is open, and never within two minutes of the machine starting. Its work is kept, as with Suspend.")
                }
            }
                .font(.caption).foregroundStyle(.secondary)
        }
    }
}

extension Machine {
    static let mostTags = 12
    static let longestTag = 24

    /// `existing` with the tags typed in `text` (separated by commas or line breaks) added: trimmed, cut to a sensible
    /// length, without repeats (capitals aside) and no more than `mostTags`. Nil when none are left.
    static func adding(tags text: String, to existing: [String]?) -> [String]? {
        var found = existing ?? []
        for piece in text.split(whereSeparator: { ",\n".contains($0) }) {
            let tag = String(piece.split(whereSeparator: \.isWhitespace).joined(separator: " ").prefix(longestTag))
                .trimmingCharacters(in: .whitespaces)
            guard !tag.isEmpty, found.count < mostTags,
                  !found.contains(where: { $0.caseInsensitiveCompare(tag) == .orderedSame }) else { continue }
            found.append(tag)
        }
        return found.isEmpty ? nil : found
    }

    static func removing(tag: String, from existing: [String]?) -> [String]? {
        let left = (existing ?? []).filter { $0 != tag }
        return left.isEmpty ? nil : left
    }
}
