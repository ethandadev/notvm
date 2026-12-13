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
                Text("Fetched from the distribution's own server, checked against its published checksum where it gives one, and made into a machine ready to install.")
            }
            Section {
                row(Installer.macos)
            } header: {
                Text("macOS")
            } footer: {
                Text("Fetched from Apple, and installed the first time the machine starts, which takes a while. Apple allows two macOS machines to run at once.")
            }
            Section {
                LabeledContent {
                    Link("Open Microsoft's Page", destination: Installer.windowsPage)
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
        .navigationTitle("Installers")
    }

    @ViewBuilder
    private func row(_ installer: Installer) -> some View {
        let downloads = library.downloads
        let state = downloads.states[installer.id]
        LabeledContent {
            switch state {
            case nil:
                Button("Download and Make a Machine") { downloads.start(installer, into: library) }
            case .failed:
                Button("Try Again") { downloads.start(installer, into: library) }
            case .finding:
                HStack {
                    ProgressView().controlSize(.small)
                    cancel(installer)
                }
            case .fetching(let done):
                HStack {
                    ProgressView(value: done).frame(width: 140)
                        .accessibilityLabel("Downloading \(installer.name)")
                    cancel(installer)
                }
            case .checking:
                HStack {
                    Label("Checking", systemImage: "checkmark.shield").foregroundStyle(.secondary)
                    cancel(installer)
                }
            }
        } label: {
            VStack(alignment: .leading) {
                Text(installer.name)
                if case .failed(let why) = state {
                    Text(why).font(.caption).foregroundStyle(.red)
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
    }
}
