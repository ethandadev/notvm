import AppKit
import SwiftUI

/// The guest's IPv4 address as a running machine says it (`ctl address`, in `crates/notvm-cli/src/control.rs`).
struct GuestAddress: Equatable, Sendable {
    /// Where the address is good.
    enum Reach: String, Sendable { case nat, bridged, machines }

    let address: String
    let reach: Reach
    /// Seconds from the start to the first DHCP answer; nil for a machine that was resumed.
    let joined: Int?

    /// From `address <ip> <reach> [joined=<seconds>]`. Nil for `address none` and for any other answer, such as that of
    /// a machine started by an earlier notvm.
    init?(_ answer: String) {
        let words = answer.split(separator: " ").map(String.init)
        guard (3...4).contains(words.count), words[0] == "address", let reach = Reach(rawValue: words[2]) else {
            return nil
        }
        var numbers = in_addr()
        guard inet_pton(AF_INET, words[1], &numbers) == 1 else { return nil }
        var seconds: Int?
        if words.count == 4 {
            guard words[3].hasPrefix("joined="), let found = Int(words[3].dropFirst(7)), found >= 0 else { return nil }
            seconds = found
        }
        address = words[1]
        self.reach = reach
        joined = seconds
    }

    /// What the address is good for.
    var use: String {
        switch reach {
        case .nat:
            String(localized: "Private: only this Mac can reach the machine, through forwarded ports.")
        case .bridged:
            String(localized: "The machine’s own address on your network.")
        case .machines:
            String(localized: "An address among your virtual machines, which this Mac cannot reach.")
        }
    }

    /// That the machine has joined a network, and how soon. Not that it is ready, which nothing here can tell.
    var joinedWords: String? {
        joined.map { String(localized: "Joined the network after \($0) s") }
    }
}

/// The address of a running machine, with a button that copies it. It asks while it is on the page.
struct GuestAddressRow: View {
    @Environment(Library.self) private var library
    let disk: String
    /// What was last heard, and of which disk: the row stays when the page goes to another machine.
    @State private var heard: (disk: String, address: GuestAddress)?
    @State private var copied: String?

    private var found: GuestAddress? { heard?.disk == disk ? heard?.address : nil }

    var body: some View {
        LabeledContent {
            if let found {
                VStack(alignment: .trailing, spacing: 2) {
                    HStack(spacing: Space.small) {
                        Text(verbatim: found.address).monospacedDigit().textSelection(.enabled)
                        copyButton(found.address)
                    }
                    if let joined = found.joinedWords {
                        Text(joined).font(.caption).foregroundStyle(.secondary)
                    }
                }
            } else {
                Text("Not known yet").foregroundStyle(.secondary)
            }
        } label: {
            Text("Address")
            if let found { Text(found.use) }
        }
        .task(id: disk) { await watch() }
    }

    private func copyButton(_ address: String) -> some View {
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(address, forType: .string)
            copied = address
            // The tick is all that shows it, which is not heard.
            AccessibilityNotification.Announcement(String(localized: "Copied")).post()
        } label: {
            Image(systemName: copied == address ? "checkmark" : "doc.on.doc").frame(width: 20, height: 20)
                .contentShape(.rect)
                .contentTransition(.symbolEffect(.replace))
        }
        .buttonStyle(.borderless)
        .help("Copy the address")
        .accessibilityLabel(copied == address ? "Copied" : "Copy the address")
        .task(id: copied) {
            guard copied != nil else { return }
            try? await Task.sleep(for: .seconds(1.5))
            copied = nil
        }
    }

    /// Asked again and again: a restart inside the machine, or a second lease, takes the address away or changes it.
    private func watch() async {
        let disk = disk
        guard !library.stillLife else {
            let posed = library.machines.first { $0.disk == disk }.flatMap { library.posedAddresses[$0.id] }
            heard = posed.flatMap(GuestAddress.init).map { (disk, $0) }
            return
        }
        while !Task.isCancelled {
            let answer = await Task.detached { Control.ask(disk, "address", within: 1000) }.value
            if Task.isCancelled { return }
            heard = answer.flatMap(GuestAddress.init).map { (disk, $0) }
            try? await Task.sleep(for: .seconds(2))
        }
    }
}
