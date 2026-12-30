import Foundation

extension Library {
    /// Whether notvm said, as it started the machine, that it could not read the fingerprint reader's templates. It is
    /// said before the system in the machine runs, so only the start of the log is looked at.
    nonisolated static func forgotFingerprints(inLog log: URL) -> Bool {
        guard let file = openToRead(log) else { return false }
        defer { try? file.close() }
        let head = String(decoding: (try? file.read(upToCount: 1 << 16)) ?? Data(), as: UTF8.self)
        return head.split(whereSeparator: \.isNewline)
            .contains { $0.hasPrefix("[notvm] the machine has forgotten its fingerprints") }
    }

    /// Say once, of a machine started here, that its fingerprints are gone: in a notification when the main window is
    /// not there to say it.
    func lookForForgottenFingerprints(of id: UUID) {
        guard !forgottenSaid.contains(id), isStartedHere(id), let machine = machines.first(where: { $0.id == id }),
              machine.fingerprint == true || machine.advanced.options.contains("--fingerprint"),
              Self.forgotFingerprints(inLog: log(of: id)) else { return }
        forgottenSaid.insert(id)
        let words = String(localized: "“\(machine.name)” has forgotten its fingerprints: add them again.")
        if notifyIfUnseen(machine.name, words, id: "\(id.uuidString).fingerprints") { return }
        Notices.shared.post(words, symbol: "touchid", lasting: .seconds(20))
    }
}
