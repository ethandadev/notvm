import SwiftUI

/// Makes a machine with an empty disk, to install a system on from an image.
struct NewMachineView: View {
    @Environment(Library.self) private var library
    @Environment(\.dismiss) private var dismiss
    let made: (UUID) -> Void

    @State private var name = "New machine"
    @State private var system = Machine.System.linux
    @State private var gigabytes = Settings.newDisk
    @State private var installer: URL?
    @State private var choosing = false
    /// The system to fetch, rather than an image of the user's own.
    @State private var fetched: Installer?

    private var state: Downloads.State? { fetched.flatMap { library.downloads.states[$0.id] } }
    private var offer: Downloads.Offer? { if case .offered(let offer) = state { offer } else { nil } }

    var body: some View {
        Form {
            Section {
                TextField("Name", text: $name)
                Picker("Install", selection: chosen) {
                    Text("From my own image").tag(String?.none)
                    ForEach(Installer.all + [Installer.macos]) { Text($0.name).tag(String?.some($0.id)) }
                }
                if fetched == nil {
                    Picker("System", selection: $system) {
                        ForEach(Machine.System.allCases) { Text($0.rawValue).tag($0) }
                    }
                }
                ValueStepper(title: "Disk size", shown: "\(gigabytes) GB", value: $gigabytes, range: 16...1024,
                             step: 16)
                if let fetched {
                    download(fetched)
                } else {
                    LabeledContent(existingDisk == nil ? "Installer image" : "Existing disk") {
                        Text(installer?.lastPathComponent ?? "None").lineLimit(1).truncationMode(.middle)
                        Button("Choose…") { choosing = true }
                    }
                    if system == .windows && existingDisk == nil && installer == nil {
                        LabeledContent("No Windows file yet?") { WindowsGuideButton() }
                    }
                    Group {
                        if existingDisk != nil {
                            Text("This is a disk from another program. The machine gets a copy of it as its disk, at least as large as chosen above, and your file is not changed.")
                        } else if system == .macos {
                            Text("Choose a macOS restore file (.ipsw), or pick macOS under Install to download it. The disk takes up space on the Mac only as the machine fills it.")
                        } else {
                            Text("Choose an installer file (.iso) made for ARM computers. For Windows, download it from Microsoft first. The disk takes up space on the Mac only as the machine fills it.")
                        }
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                }
            } header: {
                // The sheet has no title of its own.
                Text("New Machine").font(.title3.bold())
            }
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .onAppear {
            system = library.preferredSystem
            // As if picked here: the name, the size of the download and the button all follow.
            if let id = library.takePreferredInstaller() { chosen.wrappedValue = id }
            // The file the welcome was given, for a system that is installed from one.
            if let url = FirstImage.shared.take(), fetched == nil { installer = url }
        }
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") {
                    turnDown()
                    dismiss()
                }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button(fetched == nil ? "Create" : offer?.kept == true ? "Install" : "Download and Install") {
                    if let fetched {
                        library.downloads.download(fetched, into: library, name: name, gigabytes: gigabytes)
                        // Where its progress shows, and where it can be stopped.
                        library.page = .installers
                    } else if let existingDisk {
                        Task {
                            if let id = await library.importDisk(
                                existingDisk, name: name, system: system, gigabytes: gigabytes) { made(id) }
                        }
                    } else if let id = library.create(
                        name: name, system: system, gigabytes: gigabytes, installer: installer) {
                        made(id)
                    }
                    dismiss()
                }
                .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty || (fetched != nil && offer == nil)
                    || lacksRestoreImage)
            }
        }
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.data, .diskImage]) { result in
            if case .success(let url) = result {
                installer = url
                system = Machine.System.guess(from: url.lastPathComponent)
            }
        }
    }

    /// The chosen image, if it is another program's disk rather than an installer.
    private var existingDisk: URL? {
        installer.flatMap { Library.isForeign($0) ? $0 : nil }
    }

    /// A macOS machine of one's own image is made from a restore file, and cannot start without one.
    private var lacksRestoreImage: Bool {
        fetched == nil && system == .macos && installer?.pathExtension.lowercased() != "ipsw"
    }

    private var chosen: Binding<String?> {
        Binding { fetched?.id } set: { id in
            turnDown()
            let untouched = name == "New machine" || name == fetched?.shortName
            fetched = (Installer.all + [Installer.macos]).first { $0.id == id }
            if untouched { name = fetched?.shortName ?? "New machine" }
            guard let fetched else { return }
            system = fetched.system
            // macOS does not install on less.
            if fetched.system == .macos { gigabytes = max(gigabytes, 64) }
            // Asks only what the newest image is called and how large it is.
            if offer == nil { library.downloads.find(fetched, into: library) }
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
            LabeledContent("Download") { OfferText(offer: offer, fallback: installer.size, font: .callout) }
        case .failed(let why):
            LabeledContent("Download") {
                Text(why).font(.caption).foregroundStyle(.red)
                Button("Try Again") { library.downloads.find(installer, into: library) }
            }
        case .fetching, .checking:
            Text("Already downloading. Get an Installer shows how far it is.")
                .font(.caption).foregroundStyle(.secondary)
        case .finding:
            LabeledContent("Download") { ProgressView().controlSize(.small) }
        case nil:
            LabeledContent("Download") {
                Button("Look Again") { library.downloads.find(installer, into: library) }
            }
        }
        VStack(alignment: .leading, spacing: 4) {
            Text("The installer opens in the machine’s window, where you answer its questions.")
            if let note = installer.note { Text(note) }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
    }
}
