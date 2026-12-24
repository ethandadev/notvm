import AppKit
import Foundation
import SwiftUI

/// Getting into a machine over SSH: the command that does it, from the port that leads to the machine's port 22.
extension Machine {
    /// The port of this Mac that leads to port 22 of the machine, if the forwarding has one.
    var sshPort: Int? {
        Self.forwards(in: advanced.forward).first { $0.guest == 22 }?.host
    }

    /// The pairs of "2222:22, 8080:80" that make sense as ports, as `notvm` reads them.
    static func forwards(in text: String) -> [(host: Int, guest: Int)] {
        text.split(whereSeparator: { ", ".contains($0) }).compactMap { pair in
            let numbers = pair.split(separator: ":", omittingEmptySubsequences: false).map { Int($0) }
            guard numbers.count == 2, let host = numbers[0], let guest = numbers[1],
                  (1...65535).contains(host), (1...65535).contains(guest) else { return nil }
            return (host, guest)
        }
    }

    /// Whether SSH can be offered at all: the program's own engine forwards ports, and only over a network.
    var canForwardPorts: Bool { system != .macos && hasNetwork }

    /// What is typed to get in: the loopback of this Mac and the port that leads to the machine. The key of the machine
    /// is kept under a name of its own, as every machine is 127.0.0.1 and a port, and the next one would otherwise be
    /// taken for an impostor of this. Nothing is written by the app: ssh itself asks before it remembers a key.
    func sshCommand(port live: Int? = nil) -> String? {
        guard canForwardPorts, let port = live ?? sshPort else { return nil }
        let alias = "notvm-" + id.uuidString.prefix(8).lowercased()
        let user = sshUser.flatMap { Self.isLoginName($0) ? $0 : nil }
        return "ssh -p \(port) -o HostKeyAlias=\(alias) \(user.map { "\($0)@" } ?? "")127.0.0.1"
    }

    /// A user name that is safe to put in a command: what accounts are called, without anything a shell would read.
    static func isLoginName(_ name: String) -> Bool {
        !name.isEmpty && name.count <= 32 && !name.hasPrefix("-")
            && name.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "._-".contains($0)) }
    }

    /// The port of this Mac to offer for SSH: 2222, or the next that the machine's other forwards have not taken.
    var sshPortToOffer: Int {
        let taken = Set(Self.forwards(in: advanced.forward).map(\.host))
        return (2222...65535).first { !taken.contains($0) } ?? 2222
    }

    /// The forwarding with 22 of the machine added.
    func forwardingForSSH() -> String {
        let pair = "\(sshPortToOffer):22"
        let existing = advanced.forward.trimmingCharacters(in: CharacterSet(charactersIn: ", "))
        return existing.isEmpty ? pair : existing + ", " + pair
    }

    /// The little program Terminal runs to open the connection.
    func sshScript() -> String? {
        sshCommand().map { "#!/bin/sh\nexec \($0)\n" }
    }
}

extension Library {
    /// Put the ssh command for the machine on the clipboard, and say so. `port` is the one a running machine has open.
    func copySSHCommand(of machine: Machine, port: Int? = nil, to clipboard: NSPasteboard = .general) {
        guard let command = machine.sshCommand(port: port) else { return }
        clipboard.clearContents()
        guard clipboard.setString(command, forType: .string) else { return }
        Notices.shared.post(String(localized: "ssh command copied"), symbol: "doc.on.clipboard")
    }

    /// Run the ssh command in a window of Terminal.
    func openSSH(of machine: Machine) {
        guard let script = machine.sshScript() else { return }
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("notvm-ssh-\(getuid())")
        let file = folder.appendingPathComponent("\(machine.id.uuidString).command")
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true,
                                                    attributes: [.posixPermissions: 0o700])
            try script.write(to: file, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        } catch {
            problem = error.localizedDescription
            return
        }
        // Terminal itself, and not whatever is made to open .command files.
        if let terminal = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.Terminal") {
            NSWorkspace.shared.open([file], withApplicationAt: terminal, configuration: NSWorkspace.OpenConfiguration())
        } else {
            NSWorkspace.shared.open(file)
        }
    }

    /// Forward a port of this Mac to 22 of the machine, for a machine that has none; at once if it runs.
    func addSSHForward(to machine: Machine) {
        var changed = machine
        changed.advanced.forward = machine.forwardingForSSH()
        update(changed)
        forwardNewPorts(of: changed)
    }
}

/// The question asked before a port is forwarded for SSH, wherever on the page it is offered.
private struct SetUpSSH: ViewModifier {
    @Environment(Library.self) private var library
    let machine: Machine
    @Binding var offering: Bool

    func body(content: Content) -> some View {
        content.confirmationDialog("Set up SSH to “\(machine.name)”?", isPresented: $offering) {
            Button("Forward Port \(String(machine.sshPortToOffer))") {
                library.addSSHForward(to: machine)
            }
        } message: {
            Text("A port of this Mac, reachable from this Mac only, then leads to port 22 of the machine. The machine needs an SSH server running.")
        }
    }
}

extension View {
    func setUpSSH(_ machine: Machine, offering: Binding<Bool>) -> some View {
        modifier(SetUpSSH(machine: machine, offering: offering))
    }
}
