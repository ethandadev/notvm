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

    var body: some View {
        Form {
            TextField("Name", text: $name)
            Picker("System", selection: $system) {
                ForEach(Machine.System.allCases) { Text($0.rawValue).tag($0) }
            }
            Stepper(value: $gigabytes, in: 16...1024, step: 16) {
                LabeledContent("Disk size", value: "\(gigabytes) GB")
            }
            LabeledContent("Installer image") {
                Text(installer?.lastPathComponent ?? "None").lineLimit(1).truncationMode(.middle)
                Button("Choose…") { choosing = true }
            }
            Text("An arm64 .iso. The disk takes up space on the Mac only as the machine fills it.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .onAppear { system = library.preferredSystem }
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Create") {
                    if let id = library.create(name: name, system: system, gigabytes: gigabytes, installer: installer) {
                        made(id)
                    }
                    dismiss()
                }
                .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.data, .diskImage]) { result in
            if case .success(let url) = result {
                installer = url
                system = Machine.System.guess(from: url.lastPathComponent)
            }
        }
    }
}
