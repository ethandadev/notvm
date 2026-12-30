import SwiftUI

/// A disk size as plus and minus reach it: the sizes drives are sold in, and the small ones below them. In steps of 16
/// from 500 GB, neither 250 nor 1000 could be reached.
struct DiskChoice: Strideable {
    static let sizes = [16, 32, 64, 128, 250, 500, 1000]
    static let all = DiskChoice(gigabytes: 16)...DiskChoice(gigabytes: 1000)
    var gigabytes: Int

    static func < (one: DiskChoice, other: DiskChoice) -> Bool { one.gigabytes < other.gigabytes }

    /// From a size that is none of these, such as what is left on a drive, the first step is to the next one that way.
    func advanced(by steps: Int) -> DiskChoice {
        var size = gigabytes
        for _ in 0..<abs(steps) {
            size = (steps > 0 ? Self.sizes.first { $0 > size } : Self.sizes.last { $0 < size }) ?? size
        }
        return DiskChoice(gigabytes: size)
    }

    func distance(to other: DiskChoice) -> Int {
        let between = Self.sizes.filter { $0 > min(gigabytes, other.gigabytes) && $0 <= max(gigabytes, other.gigabytes) }
        return other < self ? -between.count : between.count
    }
}

/// Makes a machine with an empty disk, to install a system on from an image.
struct NewMachineView: View {
    @Environment(Library.self) private var library
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openSettings) private var openSettings
    let made: (UUID) -> Void

    @State private var name = ""
    /// The name that was filled in by itself, so that a name the person typed is never replaced.
    @State private var autoName = ""
    /// Set once Create has been pressed, so that Return held down does not make two machines.
    @State private var submitted = false
    @State private var cpusOverride: Int?
    @State private var memoryOverride: Int?
    @State private var system = Machine.System.linux
    @State private var gigabytes = Settings.newDisk
    /// Whether the library's drive takes a disk's room only as it is filled, which ExFAT and HFS+ do not.
    @State private var sparse = true
    @State private var installer: URL?
    @State private var choosing = false
    /// The system to fetch, rather than an image of the user's own.
    @State private var fetched: Installer?
    @State private var encrypted = false
    @State private var password = ""
    @State private var passwordAgain = ""
    @State private var remember = false

    private var state: Downloads.State? { fetched.flatMap { library.downloads.states[$0.id] } }
    private var offer: Downloads.Offer? { if case .offered(let offer) = state { offer } else { nil } }

    var body: some View {
        Form {
            Section {
                TextField("Name", text: $name)
                Picker("Install", selection: chosen) {
                    Text("From my own image").tag(String?.none)
                    ForEach(Installer.all + [Installer.macos]) {
                        Text($0.system == .macos ? "\($0.name) (experimental)" : "\($0.name)").tag(String?.some($0.id))
                    }
                }
                if fetched == nil {
                    Picker("System", selection: $system) {
                        ForEach(Machine.System.allCases) {
                            Text($0 == .macos ? "macOS (experimental)" : "\($0.rawValue)").tag($0)
                        }
                    }
                }
                if (fetched?.system ?? system) == .macos {
                    Text("A macOS machine hasn’t been tested yet, so installing it may not work.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                if MachineNaming.isTaken(name, in: library.machines.map(\.name)) {
                    WarningLabel(text: String(localized: "A machine called “\(name.trimmingCharacters(in: .whitespaces))” already exists. You can still use the name."))
                        .font(.caption)
                }
                ValueStepper(title: "Disk size", shown: "\(gigabytes) GB",
                             value: Binding { DiskChoice(gigabytes: gigabytes) } set: { gigabytes = $0.gigabytes },
                             range: DiskChoice.all)
                Group {
                    if sparse {
                        Text("The disk takes up space on the Mac only as the machine fills it.")
                    } else {
                        Text("This kind of drive sets aside the whole disk at once.")
                    }
                }
                .font(.caption).foregroundStyle(.secondary)
                if mayEncrypt {
                    Toggle("Encrypt the disk", isOn: $encrypted)
                    if encrypted {
                        SecureField("Password", text: $password)
                        SecureField("Password again", text: $passwordAgain)
                        // Here and not under the form, which is out of sight below with the disk encrypted.
                        if let passwordRefusal {
                            Label(passwordRefusal, systemImage: "info.circle").font(.caption).foregroundStyle(.secondary)
                        }
                        Toggle("Keep it in my Keychain", isOn: $remember)
                        WarningLabel(text: DiskPassword.warning).font(.caption)
                    }
                }
                if let fetched {
                    download(fetched)
                } else {
                    LabeledContent(existingDisk == nil ? "Installer image" : "Existing disk") {
                        // In one row: bare, the two are set one under the other.
                        HStack(spacing: 8) {
                            // No wider than leaves the label its line: a long name is cut in the middle.
                            Text(installer?.lastPathComponent ?? "None").lineLimit(1).truncationMode(.middle)
                                .frame(maxWidth: 200, alignment: .trailing)
                            Button("Choose…") { choosing = true }.fixedSize()
                        }
                    }
                    if let installer, IntelImage.looks(like: installer.lastPathComponent) {
                        IntelWarning {
                            library.getARM64Installer(for: system)
                            // Windows opens in the browser, and the form waits for the file.
                            if system != .windows { dismiss() }
                        }
                    }
                    if system == .windows && existingDisk == nil && installer == nil {
                        LabeledContent("No Windows file yet?") { WindowsGuideButton() }
                    }
                    Group {
                        if existingDisk != nil {
                            Text("This is a disk from another program. The machine gets a copy of it, at least as large as the size above, and your file is not changed.")
                        } else if system == .macos {
                            Text("Choose a macOS restore file (.ipsw), or pick macOS under Install to download it.")
                        } else {
                            Text("Choose an installer file (.iso) built for ARM.")
                        }
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                }
            } header: {
                // The sheet has no title of its own.
                Text("New Machine").font(.title3.bold())
            }
            if fetched == nil, existingDisk == nil { advanced }
            if let blocker, blocker != passwordRefusal {
                Section {
                    Label(blocker, systemImage: "info.circle").font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .formStyle(.grouped)
        // Scrolls rather than clipping on a small screen.
        .frame(width: 460)
        .frame(maxHeight: 640)
        .onChange(of: system) { refreshName() }
        // Another image opened while the form is up.
        .onChange(of: library.openedImage) { takeOpenedImage() }
        .onAppear {
            // The size that fits the library's drive, before an installer is picked, which may ask for at least 64 GB.
            (gigabytes, sparse) = (library.newDiskGigabytes, library.diskVolume.sparse)
            system = library.preferredSystem
            // As if picked here: the name, the size of the download and the button all follow.
            if let id = library.takePreferredInstaller() { chosen.wrappedValue = id }
            library.downloads.measure(library)
            // The file the welcome was given, for a system that is installed from one.
            if let url = FirstImage.shared.take(), fetched == nil { installer = url }
            takeOpenedImage()
            refreshName()
            if case .encrypting(let typed, let again) = library.asked {
                (encrypted, password, passwordAgain) = (true, typed, again)
            }
        }
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") {
                    turnDown()
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
            }
            ToolbarItem(placement: .confirmationAction) {
                // The same words whatever is chosen; what Create will do is said in the form.
                Button("Create", action: create)
                    .keyboardShortcut(.defaultAction)
                    .disabled(blocker != nil || submitted)
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            library.downloads.measure(library)
        }
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.data, .diskImage]) { result in
            if case .success(let url) = result {
                installer = url
                system = Machine.System.guess(from: url.lastPathComponent)
            }
        }
    }

    /// Fill the form with an image opened from outside, over whatever was chosen.
    private func takeOpenedImage() {
        guard let url = library.openedImage else { return }
        library.openedImage = nil
        chosen.wrappedValue = nil
        installer = url
        system = Machine.System.guess(from: url.lastPathComponent)
        refreshName()
    }

    /// The chosen image, if it is another program's disk rather than an installer.
    private var existingDisk: URL? {
        installer.flatMap { Library.isForeign($0) ? $0 : nil }
    }

    /// Only for a disk notvm makes, now or once an installer has come: not a copy of another program's, nor a Mac's.
    private var mayEncrypt: Bool { (fetched != nil || existingDisk == nil) && system != .macos }

    private var passwordRefusal: String? {
        mayEncrypt && encrypted ? DiskPassword.refusal(password, again: passwordAgain) : nil
    }

    /// A macOS machine of one's own image is made from a restore file, and cannot start without one.
    private var lacksRestoreImage: Bool {
        fetched == nil && system == .macos && installer?.pathExtension.lowercased() != "ipsw"
    }

    private var chosen: Binding<String?> {
        Binding { fetched?.id } set: { id in
            turnDown()
            fetched = (Installer.all + [Installer.macos]).first { $0.id == id }
            guard let fetched else {
                refreshName()
                return
            }
            system = fetched.system
            refreshName()
            // macOS does not install on less.
            if fetched.system == .macos { gigabytes = max(gigabytes, 64) }
            // Asks only what the newest image is called and how large it is.
            if offer == nil { library.downloads.find(fetched, into: library) }
        }
    }

    /// What the name is by itself: the installer's, or the system's, made different from the machines there are.
    private func refreshName() {
        guard name.trimmingCharacters(in: .whitespaces).isEmpty || name == autoName else { return }
        autoName = MachineNaming.defaultName(
            base: fetched?.shortName ?? system.rawValue, existing: library.machines.map(\.name))
        name = autoName
    }

    /// Why Create cannot be pressed yet, said under the form.
    private var blocker: String? {
        if name.trimmingCharacters(in: .whitespaces).isEmpty { return String(localized: "Give the machine a name.") }
        if fetched != nil {
            switch state {
            case .offered(let offer):
                return fetched.flatMap { library.downloads.shortfall(of: offer, for: $0) } == nil ? nil
                    : String(localized: "There is not enough room on this Mac for this download.")
            case .finding: return String(localized: "Looking up the newest installer…")
            case .failed: return String(localized: "The installer could not be looked up. Try again above.")
            case .fetching, .checking:
                return String(localized: "This installer is already downloading. Get an Installer shows how far it is.")
            case nil: return String(localized: "Look up the installer first.")
            }
        }
        if let passwordRefusal { return passwordRefusal }
        if lacksRestoreImage {
            return String(localized: "A macOS machine needs a restore file (.ipsw). Choose one, or pick macOS under Install to download it.")
        }
        return nil
    }

    private func create() {
        guard blocker == nil, !submitted else { return }
        submitted = true
        // As Rename does: spaces typed round a name are not part of it.
        let name = name.trimmingCharacters(in: .whitespaces)
        if let fetched {
            library.downloads.download(
                fetched, into: library, name: name, gigabytes: gigabytes,
                lock: mayEncrypt && encrypted ? DiskLock(password: password, remember: remember) : nil)
            // Where its progress shows, and where it can be stopped.
            library.page = .installers
        } else if let existingDisk {
            Task {
                if let id = await library.importDisk(existingDisk, name: name, system: system, gigabytes: gigabytes) {
                    made(id)
                }
            }
        } else if mayEncrypt && encrypted {
            let (password, remember, gigabytes, system, installer) = (password, remember, gigabytes, system, installer)
            Task {
                if let id = await library.createEncrypted(name: name, system: system, gigabytes: gigabytes,
                                                          installer: installer, password: password, remember: remember) {
                    applyOverrides(to: id)
                    made(id)
                }
            }
        } else if let id = library.create(name: name, system: system, gigabytes: gigabytes, installer: installer) {
            applyOverrides(to: id)
            made(id)
        }
        dismiss()
    }

    /// The cores and memory chosen under Advanced, set on the machine just made.
    private func applyOverrides(to id: UUID) {
        guard cpusOverride != nil || memoryOverride != nil,
              var machine = library.machines.first(where: { $0.id == id }) else { return }
        if let cpusOverride { machine.cpus = cpusOverride }
        if let memoryOverride { machine.memoryGB = memoryOverride }
        library.update(machine)
    }

    /// What a machine of this system gets from the settings.
    private var usual: (cpus: Int, memoryGB: Int) {
        system == .macos ? (Settings.newCPUs, Settings.newMemory) : Settings.newSize(for: Settings.newModel)
    }

    private var advanced: some View {
        Section {
            DisclosureGroup("Advanced") {
                ValueStepper(title: "Processor cores", shown: "\(cpusOverride ?? usual.cpus)",
                             value: Binding { cpusOverride ?? usual.cpus } set: { cpusOverride = $0 },
                             range: 1...ProcessInfo.processInfo.processorCount)
                ValueStepper(title: "Memory", shown: "\(memoryOverride ?? usual.memoryGB) GB",
                             value: Binding { memoryOverride ?? usual.memoryGB } set: { memoryOverride = $0 },
                             range: 2...max(2, Machine.mostMemoryGB), step: 2)
                if cpusOverride != nil || memoryOverride != nil {
                    Button("Use the Usual Numbers") { (cpusOverride, memoryOverride) = (nil, nil) }
                        .buttonStyle(.link)
                }
            }
            HStack(spacing: 4) {
                Text("Gets \(cpusOverride ?? usual.cpus) cores and \(memoryOverride ?? usual.memoryGB) GB of memory.")
                Button("Change the usual in Settings…") {
                    UserDefaults.app.set(SettingsView.Pane.newMachines.rawValue, forKey: Settings.pane)
                    openSettings()
                    NSApp.activate()
                }
                .buttonStyle(.link)
            }
            .font(.caption).foregroundStyle(.secondary)
        }
    }

    /// Stop looking for an image, or forget the one offered. A download under way is left to finish.
    private func turnDown() {
        guard let fetched else { return }
        switch state {
        case .finding, .offered, .failed: library.downloads.cancel(fetched)
        default: break
        }
    }

    @ViewBuilder
    private func download(_ installer: Installer) -> some View {
        switch state {
        case .offered(let offer):
            LabeledContent("Installer") {
                VStack(alignment: .trailing, spacing: 2) {
                    OfferText(offer: offer, fallback: installer.size, font: .callout)
                    RoomNote(installer: installer, offer: offer)
                }
            }
        case .failed(let why):
            LabeledContent("Installer") {
                HStack(spacing: 8) {
                    WarningLabel(text: why, failed: true).font(.caption)
                    Button("Try Again") { library.downloads.find(installer, into: library) }.fixedSize()
                }
            }
        case .fetching, .checking:
            Text("Already downloading. Get an Installer shows how far it is.")
                .font(.caption).foregroundStyle(.secondary)
        case .finding:
            LabeledContent("Installer") { ProgressView().controlSize(.small) }
        case nil:
            LabeledContent("Installer") {
                Button("Look Up") { library.downloads.find(installer, into: library) }
            }
        }
        VStack(alignment: .leading, spacing: 4) {
            if offer?.kept == true {
                Text("It is already downloaded, so Create starts the installer in the machine’s window, where you answer its questions.")
            } else {
                Text("Create downloads it first, then opens the installer in the machine’s window, where you answer its questions.")
            }
            if let note = installer.note { Text(note) }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
    }
}
