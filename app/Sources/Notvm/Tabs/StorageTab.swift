import SwiftUI

/// The USB drives of a running machine, which can be plugged in and pulled out as it runs.
struct DrivesSection: View {
    @Environment(Library.self) private var library
    let machine: Machine

    var body: some View {
        if library.running.contains(machine.id), machine.hasControls, machine.hasUSB {
            Section {
                ForEach(library.drives(of: machine.id)) { drive in
                    LabeledContent {
                        Button("Eject", systemImage: "eject") {
                            library.ejectDriveWithWarning(drive, from: machine.id)
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .help("Pull the drive out of the machine")
                    } label: {
                        Text((drive.path as NSString).lastPathComponent)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(drive.path)
                        Text(kind(of: drive))
                    }
                }
                Button("Attach a Drive…") { library.chooseDrive(for: machine.id) }
                    .disabled(library.statuses[machine.id] == nil || library.suspending.contains(machine.id))
            } header: {
                Text("Drives while it runs")
            } footer: {
                Text("An .iso is a CD, and any other disk image a USB stick. A drive attached here is gone when the machine restarts or is suspended.")
            }
        }
    }

    private func kind(of drive: Drive) -> String {
        let access = drive.writable ? String(localized: "The machine can write to it") : String(localized: "Read-only")
        return drive.installer ? String(localized: "Installer image · \(access)") : access
    }
}
