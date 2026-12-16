import SwiftUI

/// Where to get an operating system to put in a machine.
struct InstallersView: View {
    @Environment(Library.self) private var library

    var body: some View {
        Form {
            Section {
                ForEach(Installer.all) { installer in
                    row(installer)
                }
            } header: {
                Text("Linux")
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Downloaded from each installer’s own website and checked for damage. notvm then makes a machine and opens the installer, where you answer its questions.")
                    ForEach(Installer.all.compactMap(\.note), id: \.self) { Text($0) }
                }
            }
            Section {
                row(Installer.macos)
            } header: {
                Text("macOS")
            } footer: {
                Text("Downloaded from Apple, and installed when the new machine starts, which takes a while. Apple allows two macOS machines to run at once.")
            }
            Section {
                LabeledContent {
                    Link("Open Microsoft’s Page", destination: Installer.windowsPage)
                } label: {
                    VStack(alignment: .leading) {
                        Text("Windows 11 (ARM64)")
                        Text("Microsoft hands this out itself and needs a licence of yours. Drop the .iso on this window when it has downloaded.")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
            } header: {
                Text("Windows")
            }
        }
        .formStyle(.grouped)
        // The name it has in the sidebar, the command palette and the empty All Machines page.
        .navigationTitle("Get an Installer")
    }

    @ViewBuilder
    private func row(_ installer: Installer) -> some View {
        let downloads = library.downloads
        let state = downloads.states[installer.id]
        LabeledContent {
            switch state {
            case nil:
                Button("Get…") { downloads.find(installer, into: library) }
                    .accessibilityLabel("Get \(installer.name)")
            case .failed:
                Button("Try Again") { downloads.find(installer, into: library) }
                    .accessibilityLabel("Try Again for \(installer.name)")
            case .offered(let offer):
                HStack {
                    Button(offer.kept ? "Install" : "Download and Install") {
                        downloads.download(installer, into: library)
                    }
                    .accessibilityLabel(offer.kept ? "Install \(installer.name)" : "Download and Install \(installer.name)")
                    cancel(installer)
                }
            case .finding:
                HStack {
                    ProgressView().controlSize(.small)
                    cancel(installer)
                }
            case .fetching(let done):
                HStack {
                    ProgressView(value: done).frame(width: 140)
                        .accessibilityLabel("Downloading \(installer.name)")
                    Text(done, format: .percent.precision(.fractionLength(0)))
                        .monospacedDigit().foregroundStyle(.secondary)
                        .frame(minWidth: 36, alignment: .trailing)
                        .accessibilityHidden(true)
                    cancel(installer)
                }
            case .checking:
                HStack {
                    Label("Checking download", systemImage: "checkmark.shield").foregroundStyle(.secondary)
                    cancel(installer)
                }
            }
        } label: {
            VStack(alignment: .leading) {
                Text(installer.name)
                if case .failed(let why) = state {
                    Text(why).font(.caption).foregroundStyle(.red)
                } else if case .offered(let offer) = state {
                    OfferText(offer: offer, fallback: installer.size)
                } else {
                    Text(installer.size).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
    }

    private func cancel(_ installer: Installer) -> some View {
        Button("Cancel", systemImage: "xmark.circle") { library.downloads.cancel(installer) }
            .labelStyle(.iconOnly).buttonStyle(.plain)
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
