import Network
import SwiftUI

/// The window that sends machines to another Mac and takes them from one. This Mac is found, and others are looked for,
/// only while it is open.
@MainActor
@Observable
final class TransferWindow {
    static let service = "_notvm-send._tcp"
    /// Wrong codes before this Mac stops listening until the window is opened again.
    static let guesses = 3

    enum Side: Hashable { case send, receive }

    var side = Side.send
    /// The Macs found, by the names they give.
    private(set) var found: [NWEndpoint] = []
    private(set) var code = TransferPairing.newCode()
    private(set) var status = ""
    private(set) var progress: Double?
    private(set) var busy = false
    private(set) var arrived: UUID?
    struct Question {
        var title: LocalizedStringKey
        var yes: LocalizedStringKey
        var why: String
    }
    /// What would be left behind, while the person is asked whether to send the machine without it.
    private(set) var asking: Question?

    private var browser: NWBrowser?
    private var listener: NWListener?
    private var work: Task<Void, Never>?
    /// The connection in use, which closing the window cuts: cancelling the work alone would let it go on.
    private var link: TransferLink?
    private var answer: CheckedContinuation<Bool, Never>?
    private var wrong = 0
    /// Codes that this Mac has begun to prove, which are not to be typed again. Kept for as long as the app runs.
    private static var burnt: Set<String> = []

    /// Set for pictures of the app, which look for no Mac and are found by none: what is chosen and typed.
    @ObservationIgnored private(set) var posed: (machine: UUID?, mac: NWEndpoint?, typed: String)?

    func pose(_ side: Side, macs: [String] = [], machine: UUID? = nil, typed: String = "", code: String = "",
              status: String = "", progress: Double? = nil, arrived: UUID? = nil, asking: Question? = nil) {
        found = macs.map { .service(name: $0, type: Self.service, domain: "local.", interface: nil) }
        posed = (machine, found.first, typed)
        (self.side, self.code, self.status) = (side, code, status)
        (self.progress, self.arrived, self.asking) = (progress, arrived, asking)
        busy = progress != nil || asking != nil
    }

    nonisolated static func name(of mac: NWEndpoint) -> String {
        if case .service(let name, _, _, _) = mac { return name }
        return "Mac"
    }

    /// Stop everything: nothing is found or listened for after this.
    func close() {
        work?.cancel()
        work = nil
        link?.close()
        link = nil
        browser?.cancel()
        browser = nil
        listener?.cancel()
        listener = nil
        reply(false)
        (busy, progress, found, status, arrived, wrong) = (false, nil, [], "", nil, 0)
        code = TransferPairing.newCode()
    }

    func open(_ side: Side, library: Library) {
        guard posed == nil else { return }
        close()
        self.side = side
        switch side {
        case .send: browse()
        case .receive: listen(library)
        }
    }

    private func browse() {
        let browser = NWBrowser(for: .bonjour(type: Self.service, domain: nil), using: .tcp)
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            Task { @MainActor in
                self?.found = results.map(\.endpoint).sorted { Self.name(of: $0) < Self.name(of: $1) }
            }
        }
        browser.start(queue: .main)
        self.browser = browser
    }

    private func listen(_ library: Library) {
        do {
            let listener = try NWListener(using: TransferLink.parameters)
            listener.service = NWListener.Service(name: TransferHost.thisMac.name, type: Self.service)
            listener.newConnectionHandler = { [weak self] connection in
                Task { @MainActor in self?.take(connection, into: library) }
            }
            listener.stateUpdateHandler = { [weak self] state in
                if case .failed(let error) = state {
                    Task { @MainActor in self?.status = error.localizedDescription }
                }
            }
            listener.start(queue: .main)
            self.listener = listener
        } catch {
            status = error.localizedDescription
        }
    }

    /// One Mac at a time.
    private func take(_ connection: NWConnection, into library: Library) {
        guard !busy, wrong < Self.guesses, listener != nil else { return connection.cancel() }
        busy = true
        // Of the machine before this one: what goes wrong with the next is to be said.
        (arrived, status) = (nil, "")
        let link = TransferLink(connection)
        self.link = link
        let used = code
        work = Task {
            // A code that somebody may have used is not good for another. What is not notvm at all never got to use it.
            var spent = true
            do {
                try await link.start()
                try await library.receiveMachine(
                    over: link, code: used, progress: { [weak self] in
                        self?.show($0, String(localized: "Receiving…"))
                    },
                    arrived: { [weak self] id in
                        self?.arrived = id
                        self?.progress = nil
                        self?.status = String(localized: "It has arrived. Start it: the other Mac is told once it has run for half a minute.")
                    })
            } catch TransferError.wrongCode {
                wrong += 1
                code = TransferPairing.newCode()
                status = String(localized: "A wrong code was typed. This is the new one.")
                if wrong >= Self.guesses {
                    listener?.cancel()
                    listener = nil
                    status = String(localized: "Too many wrong codes. Close this window and open it again to go on.")
                }
            } catch let error as TransferError {
                spent = error != .nonsense
                if !Task.isCancelled, arrived == nil { status = error.words }
            } catch {
                if !Task.isCancelled { status = error.localizedDescription }
            }
            guard !Task.isCancelled else { return }
            if spent { code = TransferPairing.newCode() }
            (busy, progress) = (false, nil)
        }
    }

    /// Send `machine` to the Mac found, with the code that it shows.
    func send(_ machine: UUID, to mac: NWEndpoint, typed: String, library: Library) {
        guard !busy, let code = TransferPairing.code(from: typed) else { return }
        guard !Self.burnt.contains(code) else {
            status = Self.usedCode
            return
        }
        busy = true
        status = String(localized: "Connecting…")
        let link = TransferLink(NWConnection(to: mac, using: TransferLink.parameters))
        self.link = link
        work = Task {
            var used = false
            do {
                try await library.sendMachine(
                    machine, over: link, code: code,
                    connect: { try await link.start() },
                    leaveBehind: { [weak self] why in
                        guard let self else { return false }
                        return await ask(Question(title: "Some things stay behind. Send it anyway?", yes: "Send It", why: why))
                    },
                    shutDown: { [weak self] why in
                        guard let self else { return false }
                        return await ask(Question(
                            title: "Send it without its saved state?", yes: "Send It Shut Down", why: why))
                    },
                    progress: { [weak self] in self?.show($0, String(localized: "Sending…")) },
                    sent: { [weak self] name in
                        self?.progress = nil
                        self?.status = String(localized: """
                            “\(name)” has it. Keep the one here until it has been started there. This window says when, \
                            while it stays open on both Macs.
                            """)
                    },
                    used: {
                        used = true
                        Self.burnt.insert(code)
                    })
                if !Task.isCancelled, library.sentMark(of: machine)?.started == true {
                    status = String(localized: "It has been started on the other Mac.")
                }
            } catch let error as TransferError {
                // A receiver that went away may have been a false one, and the real one still shows the code.
                if !Task.isCancelled {
                    status = used && (error == .lost || error == .nonsense) ? "\(error.words) \(Self.usedCode)" : error.words
                }
            } catch {
                if !Task.isCancelled { status = error.localizedDescription }
            }
            guard !Task.isCancelled else { return }
            (busy, progress) = (false, nil)
        }
    }

    private static var usedCode: String {
        String(localized: "A code is used once: choose New Code on the other Mac and type that one.")
    }

    /// Another code, for when this one has been used on a Mac that never reached this one.
    func newCode() {
        guard !busy else { return }
        code = TransferPairing.newCode()
        status = ""
    }

    private func show(_ done: Double, _ words: String) {
        (progress, status) = (done, words)
    }

    private func ask(_ question: Question) async -> Bool {
        asking = question
        return await withCheckedContinuation { answer = $0 }
    }

    func reply(_ yes: Bool) {
        asking = nil
        answer?.resume(returning: yes)
        answer = nil
    }
}

struct TransferView: View {
    static let window = "transfer"

    @Environment(Library.self) private var library
    @State private var transfer: TransferWindow
    @State private var side: TransferWindow.Side
    @State private var machine: UUID?
    @State private var mac: NWEndpoint?
    @State private var typed = ""

    @MainActor init(_ transfer: TransferWindow? = nil) {
        let transfer = transfer ?? TransferWindow()
        _transfer = State(initialValue: transfer)
        _side = State(initialValue: transfer.side)
    }

    var body: some View {
        Form {
            Picker("This Mac", selection: $side) {
                Text("Sends a Machine").tag(TransferWindow.Side.send)
                Text("Receives One").tag(TransferWindow.Side.receive)
            }
            .pickerStyle(.segmented)
            .disabled(transfer.busy)
            if side == .send { sending } else { receiving }
            if let progress = transfer.progress {
                ProgressView(value: progress)
            }
            if !transfer.status.isEmpty {
                Text(transfer.status).foregroundStyle(.secondary).textSelection(.enabled)
            }
            // Under the words that say to start it, and apart from what is left of another.
            if side == .receive { arrivals }
        }
        .formStyle(.grouped)
        .frame(width: 480, height: 420)
        .roundControls()
        .onAppear {
            transfer.open(side, library: library)
            if let posed = transfer.posed { (machine, mac, typed) = posed }
        }
        .onDisappear { transfer.close() }
        // A window that is closed may be kept, so its closing is listened for as well.
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.willCloseNotification)) { note in
            if (note.object as? NSWindow)?.identifier?.rawValue.contains(Self.window) == true { transfer.close() }
        }
        .onChange(of: side) { transfer.open(side, library: library) }
        .confirmationDialog(
            transfer.asking?.title ?? "",
            isPresented: Binding(get: { transfer.asking != nil }, set: { if !$0 { transfer.reply(false) } })
        ) {
            Button(transfer.asking?.yes ?? "") { transfer.reply(true) }
            Button("Cancel", role: .cancel) { transfer.reply(false) }
        } message: {
            Text(transfer.asking?.why ?? "")
        }
    }

    @ViewBuilder private var sending: some View {
        Section {
            Picker("Machine", selection: $machine) {
                Text("Choose a machine").tag(UUID?.none)
                ForEach(library.machines) { Text($0.name).tag(UUID?.some($0.id)) }
            }
            Picker("To", selection: $mac) {
                Text(transfer.found.isEmpty ? "Looking for Macs…" : "Choose a Mac").tag(NWEndpoint?.none)
                ForEach(transfer.found, id: \.self) { Text(TransferWindow.name(of: $0)).tag(NWEndpoint?.some($0)) }
            }
            TextField("Code shown there", text: $typed, prompt: Text("6 digits"))
                .monospacedDigit()
        } footer: {
            Text("On the other Mac, open this window in notvm and choose Receives One.")
        }
        Button("Send") {
            if let machine, let mac { transfer.send(machine, to: mac, typed: typed, library: library) }
            typed = ""
        }
        .buttonStyle(.borderedProminent)
        .frame(maxWidth: .infinity, alignment: .trailing)
        .disabled(transfer.busy || machine == nil || mac == nil || TransferPairing.code(from: typed) == nil)
    }

    @ViewBuilder private var receiving: some View {
        Section {
            LabeledContent("Code") {
                // In one row, centred: bare, the button is set at the top of the large digits.
                HStack(spacing: Space.medium) {
                    Text(verbatim: "\(transfer.code.prefix(3)) \(transfer.code.suffix(3))")
                        .font(.largeTitle.monospacedDigit())
                        .foregroundStyle(.primary)
                        .accessibilityLabel(transfer.code.map(String.init).joined(separator: " "))
                        .textSelection(.enabled)
                    Button("New Code") { transfer.newCode() }
                        .disabled(transfer.busy)
                }
            }
        } footer: {
            Text("Type this on the Mac that sends. Whoever types it can send a machine to this Mac.")
        }
    }

    @ViewBuilder private var arrivals: some View {
        if let id = transfer.arrived, let machine = library.machines.first(where: { $0.id == id }) {
            Button("Start “\(machine.name)”") { library.start(machine) }
                .buttonStyle(.borderedProminent)
                .frame(maxWidth: .infinity, alignment: .trailing)
                .disabled(library.running.contains(id))
        }
        if !transfer.busy && !library.unfinishedTransfers.isEmpty {
            Section {
                LabeledContent("A machine arrived only in part.") {
                    Button("Discard It") { library.discardUnfinishedTransfers() }
                }
            }
        }
    }
}

/// What a machine's page says of one that went to another Mac.
struct SentNote: View {
    @Environment(Library.self) private var library
    let machine: Machine

    var body: some View {
        if let sent = library.sentMark(of: machine.id) {
            PageBanner(symbol: "paperplane", color: .secondary,
                       dismiss: { library.forgetSentMark(of: machine.id) }) {
                Text(sent.started
                     ? "Sent to “\(sent.to)”, where it has been started. This one is still here."
                     : "Sent to “\(sent.to)”. Keep this one until it has been started there.")
                    .font(.callout)
            } actions: {}
            .padding(.horizontal, Space.page)
            .padding(.bottom, Space.small)
        }
    }
}
