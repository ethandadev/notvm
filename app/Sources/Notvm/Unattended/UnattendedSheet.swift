import SwiftUI

/// The account and the desktop, asked for once, after which the installer asks nothing.
struct UnattendedSheet: View {
    @Environment(Library.self) private var library
    @Environment(\.dismiss) private var dismiss
    let installer: Installer

    @State private var fullName = ""
    /// As typed; while nil, it is made of the name.
    @State private var typedUser: String?
    @State private var password = ""
    @State private var again = ""
    @State private var desktop = DebianAnswers.Desktop.xfce
    @State private var keyboard = DebianAnswers.Keyboard.of(region: Locale.current.region?.identifier)

    private var userName: String { typedUser ?? Account.userName(from: fullName) }

    /// What keeps the button from being pressed, said under the fields once there is something to say it of.
    private var missing: String? {
        if diskTooSmall {
            return String(localized: "New disks here are too small for a desktop. Choose \(Self.smallestDisk) GB or more in Settings.")
        }
        if !userName.isEmpty && !Account.canBeUser(userName) {
            return String(localized: "A user name is lower-case letters and digits, starts with a letter, and is not one the system has already.")
        }
        if !again.isEmpty && password != again { return String(localized: "The two passwords differ.") }
        return nil
    }

    /// Under this a desktop does not fit with room to use it.
    static let smallestDisk = 16

    /// The disk the machine will be made with, as a download makes it.
    private var diskTooSmall: Bool {
        !library.diskVolume.sparse && library.newDiskGigabytes < Self.smallestDisk
    }

    private var complete: Bool {
        Account.canBeUser(userName) && !password.isEmpty && password == again && !diskTooSmall
    }

    var body: some View {
        Form {
            Section {
                TextField("Your name", text: $fullName)
                TextField("User name", text: Binding(get: { userName }, set: { typedUser = $0 }))
                    .autocorrectionDisabled()
                SecureField("Password", text: $password)
                SecureField("Password again", text: $again)
            } header: {
                Text("Set Up \(installer.shortName) by Itself").font(.title3.bold())
            } footer: {
                if let missing { WarningLabel(text: missing, failed: true).font(.caption) }
            }
            Section {
                Picker("Desktop", selection: $desktop) {
                    ForEach(DebianAnswers.Desktop.verified, id: \.self) { Text($0.title).tag($0) }
                }
                Picker("Keyboard", selection: $keyboard) {
                    ForEach(DebianAnswers.Keyboard.allCases, id: \.self) { Text($0.title).tag($0) }
                }
            } footer: {
                Text("notvm answers the installer’s questions and erases only the new machine’s empty disk. The system is in English. The installer fetches the desktop from Debian, so it needs the internet and takes a while; the machine then starts again, at its login screen. Your password is not kept.")
            }
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .fixedSize(horizontal: false, vertical: true)
        .onAppear {
            guard case .account(let name, let user, let password, let again) = library.asked else { return }
            (fullName, typedUser, self.password, self.again) = (name, user, password, again)
        }
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Install") { install() }.disabled(!complete)
            }
        }
    }

    private func install() {
        let account = Account(fullName: fullName.isEmpty ? userName : fullName, userName: userName, password: password)
        (password, again) = ("", "")
        library.downloads.download(
            installer, into: library,
            answers: DebianAnswers(account: account, desktop: desktop, keyboard: keyboard))
        dismiss()
    }
}
