import CryptoKit
import Foundation
import Network

/// Why a machine could not go from one Mac to another, or the pairing of the two.
enum TransferError: Error, Equatable {
    /// The code typed on the sending Mac is not the one the receiving Mac shows, or somebody stands between them.
    case wrongCode
    /// The other side went away, or said nothing for too long.
    case lost
    /// The other side does not speak as notvm does.
    case nonsense
    /// Refused, in words for the person.
    case refused(String)

    var words: String {
        switch self {
        case .wrongCode:
            String(localized: "The code did not match. Ask for the new code on the other Mac and type that.")
        case .lost:
            String(localized: "The connection was lost. Send again to go on from where it stopped.")
        case .nonsense: String(localized: "The other Mac did not answer as notvm does.")
        case .refused(let why): why
        }
    }
}

/// One connection, in frames of a length and that many bytes. After pairing every frame is sealed.
final class TransferLink: @unchecked Sendable {
    private let connection: NWConnection
    private static let queue = DispatchQueue(label: "notvm.transfer")

    /// Tests cut the connection once this many frames have gone or come.
    var cutAfter: Int?
    private var frames = 0
    private var sealing: (key: SymmetricKey, count: UInt64)?
    private var opening: (key: SymmetricKey, count: UInt64)?

    init(_ connection: NWConnection) {
        self.connection = connection
    }

    /// How two Macs connect. The one may wait an hour for the other to check what it was sent, with nothing said
    /// meanwhile, so macOS asks after half a minute of silence whether the other Mac is still there: one that lost its
    /// power or its network is given up after two minutes, not after that hour.
    static var parameters: NWParameters {
        let tcp = NWProtocolTCP.Options()
        tcp.enableKeepalive = true
        tcp.keepaliveIdle = 30
        tcp.keepaliveInterval = 10
        tcp.keepaliveCount = 9
        return NWParameters(tls: nil, tcp: tcp)
    }

    /// Connect, giving up after `timeout` seconds.
    func start(timeout: Double = 10) async throws {
        try await bounded(timeout) { finish in
            self.connection.stateUpdateHandler = { state in
                switch state {
                case .ready: finish(.success(()))
                case .failed, .cancelled: finish(.failure(TransferError.lost))
                default: break
                }
            }
            self.connection.start(queue: Self.queue)
        }
    }

    func close() {
        connection.cancel()
    }

    /// Run a callback-taking call, cancelling the connection if it has not finished in time.
    private func bounded<T: Sendable>(
        _ timeout: Double, _ body: (@escaping @Sendable (Result<T, Error>) -> Void) -> Void
    ) async throws -> T {
        let once = Once<T>()
        let late = DispatchWorkItem { [connection] in connection.cancel() }
        Self.queue.asyncAfter(deadline: .now() + timeout, execute: late)
        defer { late.cancel() }
        return try await withCheckedThrowingContinuation { continuation in
            once.continuation = continuation
            body { once.finish($0) }
        }
    }

    private func counted() throws {
        frames += 1
        if let cutAfter, frames > cutAfter {
            close()
            throw TransferError.lost
        }
    }

    func send(_ payload: Data, timeout: Double = 60) async throws {
        try counted()
        var body = payload
        if var seal = sealing {
            let box = try ChaChaPoly.seal(payload, using: seal.key, nonce: Self.nonce(seal.count))
            body = box.ciphertext + box.tag
            seal.count += 1
            sealing = seal
        }
        var length = UInt32(body.count).bigEndian
        var frame = Data(bytes: &length, count: 4)
        frame.append(body)
        try await bounded(timeout) { finish in
            self.connection.send(content: frame, completion: .contentProcessed { error in
                finish(error == nil ? .success(()) : .failure(TransferError.lost))
            })
        }
    }

    /// The next frame, of at most `most` bytes. A longer one is nonsense and nothing of it is read.
    func receive(most: Int, timeout: Double = 30) async throws -> Data {
        try counted()
        let head = try await read(4, timeout: timeout)
        let length = head.reduce(0) { $0 << 8 | Int($1) }
        guard length <= most + 16 else { throw TransferError.nonsense }
        var body = length == 0 ? Data() : try await read(length, timeout: timeout)
        if var open = opening {
            guard body.count >= 16 else { throw TransferError.nonsense }
            let tag = body.suffix(16)
            let box = try ChaChaPoly.SealedBox(
                nonce: Self.nonce(open.count), ciphertext: body.dropLast(16), tag: tag)
            guard let plain = try? ChaChaPoly.open(box, using: open.key) else { throw TransferError.nonsense }
            body = plain
            open.count += 1
            opening = open
        }
        return body
    }

    private func read(_ count: Int, timeout: Double) async throws -> Data {
        try await bounded(timeout) { finish in
            self.connection.receive(minimumIncompleteLength: count, maximumLength: count) { data, _, _, _ in
                finish(data?.count == count ? .success(data!) : .failure(TransferError.lost))
            }
        }
    }

    private static func nonce(_ count: UInt64) throws -> ChaChaPoly.Nonce {
        var bytes = Data(count: 4)
        var big = count.bigEndian
        bytes.append(Data(bytes: &big, count: 8))
        return try ChaChaPoly.Nonce(data: bytes)
    }

    fileprivate func seal(sending: SymmetricKey, receiving: SymmetricKey) {
        sealing = (sending, 0)
        opening = (receiving, 0)
    }

    private final class Once<T: Sendable>: @unchecked Sendable {
        var continuation: CheckedContinuation<T, Error>?
        private let lock = NSLock()
        func finish(_ result: Result<T, Error>) {
            lock.lock()
            let waiting = continuation
            continuation = nil
            lock.unlock()
            waiting?.resume(with: result)
        }
    }
}

/// Pairing by a code that the receiving Mac shows and the person types on the sending one, after Bluetooth's passkey
/// entry: an X25519 exchange, then the code proved bit by bit with commitments that both sides make before either opens.
///
/// - Nothing that depends on the code goes over the network in a form that can be tried against it later: a commitment
///   hides its bit behind 16 random bytes until it is opened.
/// - Somebody between the two Macs has a key of his own with each, and both commitments bind the pair of keys their
///   maker saw, so nothing can be passed on. He must guess each bit before the other side opens it, and the first wrong
///   one ends the pairing. The receiving Mac then makes a new code. His chance is about 1 in 50,000 for one code: he
///   may learn k bits from the sender with chance 2^-k and then guess the other 20 - k at the receiver, 21 in 2^20 in
///   all.
/// - A code is good for one pairing, on both Macs: once the sending one has opened its first bit it takes that code no
///   more, since a false receiver learns a bit each time. After three wrong ones the receiving window stops listening.
enum TransferPairing {
    static let digits = 6
    private static let rounds = 20
    private static let magic = Data("notvm send 1".utf8)

    static func newCode() -> String {
        String(format: "%06d", Int.random(in: 0..<1_000_000))
    }

    /// What a person typed, with the spaces of the code as it is shown taken out; nil unless six digits are left.
    static func code(from typed: String) -> String? {
        let digitsOnly = typed.filter { !$0.isWhitespace && $0 != "-" }
        guard digitsOnly.count == digits, digitsOnly.allSatisfy({ $0.isASCII && $0.isNumber }) else { return nil }
        return digitsOnly
    }

    /// The sending side. On return the link is sealed. `opening` is called before the first bit of the code is
    /// opened: from then on the code is used, whatever comes of this.
    static func initiate(_ link: TransferLink, code: String, opening: () async -> Void = {}) async throws {
        try await pair(link, code: code, sending: true, opening: opening)
    }

    /// The receiving side. Throws `wrongCode` when the other side guessed wrong, which burns the code.
    static func respond(_ link: TransferLink, code: String) async throws {
        try await pair(link, code: code, sending: false)
    }

    private static func pair(
        _ link: TransferLink, code: String, sending: Bool, opening: () async -> Void = {}
    ) async throws {
        guard let number = Int(code) else { throw TransferError.wrongCode }
        let mine = Curve25519.KeyAgreement.PrivateKey()
        let public32 = mine.publicKey.rawRepresentation
        let hello: Data
        if sending {
            try await link.send(magic + public32)
            hello = try await link.receive(most: 64)
        } else {
            hello = try await link.receive(most: 64)
            try await link.send(magic + public32)
        }
        guard hello.count == magic.count + 32, hello.prefix(magic.count) == magic else { throw TransferError.nonsense }
        let theirs = Data(hello.suffix(32))
        let shared = try mine.sharedSecretFromKeyAgreement(
            with: Curve25519.KeyAgreement.PublicKey(rawRepresentation: theirs))
        let (senderKey, receiverKey) = sending ? (public32, theirs) : (theirs, public32)

        for round in 0..<rounds {
            let bit = UInt8(number >> round & 1)
            let nonce = Data((0..<16).map { _ in UInt8.random(in: .min ... .max) })
            func commitment(bySender: Bool, _ nonce: Data) -> Data {
                var hash = SHA256()
                hash.update(data: magic)
                hash.update(data: Data([bySender ? 1 : 2, UInt8(round), bit]))
                hash.update(data: senderKey)
                hash.update(data: receiverKey)
                hash.update(data: nonce)
                return Data(hash.finalize())
            }
            let commit = commitment(bySender: sending, nonce)
            let their: Data
            // The sender commits and opens first, each round.
            if sending {
                try await link.send(commit)
                their = try await link.receive(most: 32)
                if round == 0 { await opening() }
                try await link.send(nonce)
                // A receiver that found our bit wrong says nothing more than an empty frame.
                let opened = try await link.receive(most: 16)
                guard opened.count == 16, commitment(bySender: false, opened) == their else { throw TransferError.wrongCode }
            } else {
                their = try await link.receive(most: 32)
                try await link.send(commit)
                let opened = try await link.receive(most: 16)
                guard opened.count == 16, commitment(bySender: true, opened) == their else {
                    try? await link.send(Data())
                    throw TransferError.wrongCode
                }
                try await link.send(nonce)
            }
        }

        func key(_ direction: String) -> SymmetricKey {
            shared.hkdfDerivedSymmetricKey(
                using: SHA256.self, salt: Data(SHA256.hash(data: magic + senderKey + receiverKey)),
                sharedInfo: Data(direction.utf8), outputByteCount: 32)
        }
        let (up, down) = (key("sender to receiver"), key("receiver to sender"))
        link.seal(sending: sending ? up : down, receiving: sending ? down : up)
    }
}
