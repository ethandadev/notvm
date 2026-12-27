import SwiftUI

/// Where to get an operating system to put in a machine.
struct InstallersView: View {
    @Environment(Library.self) private var library
    @State private var query = ""
    /// The installer whose kept download is being asked about.
    @State private var deleting: Installer?
    /// The installer being asked to set itself up.
    @State private var automatic: Installer?

    /// More than this many and a field to narrow them down is worth its room.
    static let filterAbove = 6

    private var everything: [Installer] { Installer.all + [Installer.macos] }
    private var showsFilter: Bool { everything.count > Self.filterAbove }
    private var linux: [Installer] { Installer.matching(query, in: Installer.all) }
    private var mac: [Installer] { Installer.matching(query, in: [Installer.macos]) }
    /// Windows is not an Installer, so it is found by what it says.
    private var windows: Bool {
        let words = query.split(separator: " ").map { $0.lowercased() }
        return words.allSatisfy { "windows 11 arm64 microsoft".contains($0) }
    }

    var body: some View {
        Form {
            if showsFilter {
                Section {
                    TextField("Filter", text: $query, prompt: Text("Filter installers"))
                        .labelsHidden()
                        .accessibilityLabel("Filter installers")
                }
            }
            if !linux.isEmpty {
                Section {
                    ForEach(linux) { installer in
                        row(installer)
                    }
                } header: {
                    Text("Linux and others")
                } footer: {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Looking one up finds the newest version and its size, and downloads nothing. Downloads come from each installer’s own website and are checked for damage. notvm then makes a machine and opens the installer, where you answer its questions.")
                        ForEach(linux.compactMap(\.note), id: \.self) { Text($0) }
                    }
                }
            }
            if !mac.isEmpty {
                Section {
                    ForEach(mac) { row($0) }
                } header: {
                    Text("macOS (experimental)")
                } footer: {
                    Text("A macOS machine hasn’t been tested yet, so installing it may not work. Downloaded from Apple, and installed when the new machine starts, which takes a while. Apple allows two macOS machines to run at once.")
                }
            }
            if windows {
                Section {
                    LabeledContent {
                        WindowsGuideButton()
                    } label: {
                        Label {
                            VStack(alignment: .leading) {
                                Text("Windows 11 (ARM64)")
                                Text("Microsoft hands this out itself, so you download it in your browser. You need a license of your own.")
                                    .font(.caption).foregroundStyle(.secondary)
                            }
                        } icon: {
                            Image(systemName: symbol(.windows)).foregroundStyle(.secondary).frame(width: 22)
                        }
                    }
                } header: {
                    Text("Windows")
                }
            }
            if linux.isEmpty && mac.isEmpty && !windows {
                Section {
                    Text("No installer matches “\(query)”.").foregroundStyle(.secondary)
                    Button("Show All") { query = "" }
                }
            }
        }
        .formStyle(.grouped)
        .onAppear {
            library.downloads.measure(library)
            if case .account = library.asked { automatic = Installer.all.first }
        }
        // Coming back from making room in Finder.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            library.downloads.measure(library)
        }
        .sheet(item: $automatic) { UnattendedSheet(installer: $0) }
        // The name it has in the sidebar, the command palette and the empty All Machines page.
        .navigationTitle("Get an Installer")
        .confirmationDialog(
            "Delete the download of “\(deleting?.shortName ?? "")”?",
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })
        ) {
            Button("Delete Download", role: .destructive) {
                if let deleting { library.downloads.deleteKept(deleting, into: library) }
                deleting = nil
            }
        } message: {
            if let deleting, case .offered(let offer) = library.downloads.states[deleting.id],
               let bytes = Downloads.keptBytes(offer, in: library.installers) {
                Text("This frees \(bytes.formatted(.byteCount(style: .file))). A machine that still has it as its installer will no longer find it. It can be downloaded again.")
            } else {
                Text("A machine that still has it as its installer will no longer find it. It can be downloaded again.")
            }
        }
    }

    @ViewBuilder
    private func row(_ installer: Installer) -> some View {
        let downloads = library.downloads
        let state = downloads.states[installer.id]
        LabeledContent {
            switch state {
            case nil:
                Button("Look Up") { downloads.find(installer, into: library) }
                    .help("Finds the newest version and how large it is. Nothing is downloaded yet.")
                    .accessibilityLabel("Look up \(installer.name)")
            case .failed:
                Button("Try Again") { downloads.find(installer, into: library) }
                    .accessibilityLabel("Try Again for \(installer.name)")
            case .offered(let offer):
                HStack {
                    Button(offer.kept ? "Install" : "Download and Install") {
                        downloads.download(installer, into: library)
                    }
                    .accessibilityLabel(offer.kept ? "Install \(installer.name)" : "Download and Install \(installer.name)")
                    .disabled(downloads.shortfall(of: offer, for: installer) != nil)
                    if installer.installsItself {
                        Button("Set Up by Itself…") { automatic = installer }
                            .help("Asks for a name and a password, and then installs without a question")
                            .accessibilityLabel("Set Up \(installer.name) by Itself")
                            .disabled(downloads.shortfall(of: offer, for: installer) != nil)
                    }
                    if offer.kept { keptMenu(installer, offer) }
                    cancel(installer)
                }
            case .finding:
                HStack {
                    ProgressView().controlSize(.small)
                    cancel(installer)
                }
            case .fetching(let progress):
                HStack {
                    ProgressView(value: progress.fraction).progressViewStyle(.linear).frame(width: 140)
                        .accessibilityLabel("Downloading \(installer.name)")
                        .accessibilityValue(progress.words)
                    cancel(installer)
                }
            case .checking:
                HStack {
                    ProgressView().controlSize(.small)
                        .accessibilityLabel("Checking \(installer.name)")
                    cancel(installer)
                }
            }
        } label: {
            Label {
                VStack(alignment: .leading) {
                    Text(installer.name)
                    if case .failed(let why) = state {
                        WarningLabel(text: why, failed: true).font(.caption)
                    } else if case .offered(let offer) = state {
                        OfferText(offer: offer, fallback: installer.size)
                        Text(library.downloads.trustWords(installer)).font(.caption).foregroundStyle(.secondary)
                        RoomNote(installer: installer, offer: offer)
                    } else if case .fetching(let progress) = state {
                        Text(progress.words).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                        Text("Then: check, make the machine, start the installer")
                            .font(.caption).foregroundStyle(.secondary)
                    } else if case .checking = state {
                        Label(Downloads.checkingWords(installer), systemImage: "checkmark.shield")
                            .font(.caption).foregroundStyle(.secondary)
                    } else {
                        Text(installer.size).font(.caption).foregroundStyle(.secondary)
                    }
                }
            } icon: {
                Image(systemName: symbol(installer.system)).foregroundStyle(.secondary).frame(width: 22)
            }
        }
        .contextMenu {
            if case .offered(let offer) = state, offer.kept {
                Button("Show in Finder") { reveal(offer) }
                Button("Delete Download…", role: .destructive) { deleting = installer }
            }
        }
    }

    /// What can be done with the file of a download that is kept.
    private func keptMenu(_ installer: Installer, _ offer: Downloads.Offer) -> some View {
        Menu {
            Button("Show in Finder", systemImage: "folder") { reveal(offer) }
            Button("Delete Download…", systemImage: "trash", role: .destructive) { deleting = installer }
        } label: {
            Label { Text("Downloaded file") } icon: { Image.roundMenuDots }.labelStyle(.iconOnly)
        }
        .menuStyle(.button)
        .menuIndicator(.hidden)
        .buttonBorderShape(.circle)
        .fixedSize()
        .foregroundStyle(.primary)
        // The dots are a drawn picture with no line of text, which the row lines its parts up by.
        .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 5 }
        .help("Show the downloaded file, or delete it to free its room")
        .accessibilityLabel("Downloaded file of \(installer.name)")
    }

    private func reveal(_ offer: Downloads.Offer) {
        NSWorkspace.shared.activateFileViewerSelecting([Downloads.keptFile(offer, in: library.installers)])
    }

    private func cancel(_ installer: Installer) -> some View {
        Button { library.downloads.cancel(installer) } label: {
            Label("Cancel", systemImage: "xmark").labelStyle(.iconOnly).frame(width: 16, height: 16)
        }
            .buttonBorderShape(.circle)
            .help("Cancel")
            .accessibilityLabel("Cancel \(installer.name)")
    }
}

/// The file that would be fetched and how large it is.
struct OfferText: View {
    let offer: Downloads.Offer
    /// Said when the server did not say how large the file is.
    let fallback: String
    var font = Font.caption

    var body: some View {
        Group {
            if offer.kept {
                Text("\(offer.file), already downloaded")
            } else {
                Text("\(offer.file), \(offer.size ?? fallback)")
            }
        }
        .font(font).foregroundStyle(.secondary)
    }
}
