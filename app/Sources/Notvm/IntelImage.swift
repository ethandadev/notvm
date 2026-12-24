import SwiftUI

/// An installer built for Intel's processors, which a machine on this Mac cannot start. Told from the file's name alone,
/// and only ever warned of.
enum IntelImage {
    static func looks(like name: String) -> Bool {
        let name = name.lowercased()
        // A name that also says ARM, as of an image for both, is not warned of.
        guard !name.contains("arm64"), !name.contains("aarch64") else { return false }
        return name.range(of: #"(^|[^a-z0-9])(amd64|x86[_-]64|x64|x86|i[36]86)([^a-z0-9]|$)"#,
                          options: .regularExpression) != nil
    }

    static var warning: String {
        String(localized: "This looks like an Intel image. This Mac needs one built for ARM64.")
    }
}

extension Library {
    /// Where an image that does fit is to be had: Microsoft's own page for Windows, and otherwise Get an Installer.
    func getARM64Installer(for system: Machine.System) {
        if system == .windows {
            NSWorkspace.shared.open(Installer.windowsPage)
        } else {
            page = .installers
        }
    }
}

/// The warning under a chosen Intel image, with the way to one that will start.
struct IntelWarning: View {
    let get: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Label(IntelImage.warning, systemImage: "exclamationmark.triangle")
                .font(.caption)
                .foregroundStyle(.orange)
                .fixedSize(horizontal: false, vertical: true)
            Button("Get an ARM64 Installer", action: get)
                .buttonStyle(.link)
                .font(.caption)
        }
    }
}
