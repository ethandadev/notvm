import CryptoKit
import Foundation
import Network
import Testing

@testable import Notvm

/// The one listener of all the links here, on loopback: nothing is advertised and nothing is heard from outside the
/// Mac. With one for each link, ports came round again while the Mac still held them for a connection just closed.
@MainActor private enum Loopback {
    private static var listener: NWListener?
    private static let (accepted, hand) = AsyncStream.makeStream(of: NWConnection.self)

    static func port() async throws -> NWEndpoint.Port {
        if let port = listener?.port { return port }
        let parameters = TransferLink.parameters
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        let new = try NWListener(using: parameters)
        new.newConnectionHandler = { [hand] in hand.yield($0) }
        let (states, say) = AsyncStream.makeStream(of: Bool.self)
        new.stateUpdateHandler = {
            switch $0 {
            case .ready: say.yield(true)
            case .failed, .cancelled: say.finish()
            default: break
            }
        }
        new.start(queue: .global())
        guard await states.first(where: { $0 }) != nil, let port = new.port else { throw TransferError.lost }
        listener = new
        return port
    }

    /// The listener's end of the connection that comes from `port`. Others are of links that were given up.
    static func end(from port: NWEndpoint.Port) async throws -> NWConnection {
        for await connection in accepted {
            if case .hostPort(_, port) = connection.endpoint { return connection }
            connection.cancel()
        }
        throw TransferError.lost
    }
}

/// Two ends of a connection over loopback, to the listener here unless another port is given.
@MainActor private func loopback(to other: NWEndpoint.Port? = nil) async throws -> (TransferLink, TransferLink) {
    let port = try await Loopback.port()
    let connection = NWConnection(host: "127.0.0.1", port: other ?? port, using: TransferLink.parameters)
    let one = TransferLink(connection)
    // Connected first: the listener is handed nothing where this fails, and waiting for it would have no end.
    try await one.start()
    guard case .hostPort(_, let mine)? = connection.currentPath?.localEndpoint else { throw TransferError.lost }
    let two = TransferLink(try await Loopback.end(from: mine))
    try await two.start()
    return (one, two)
}

private let piece = 8192

private func host(_ chip: String = "Apple M1", _ version: String = "1.2.0") -> TransferHost {
    TransferHost(name: "Other Mac", chip: chip, version: version, cpus: 64, memoryGB: 512)
}

/// Two libraries on one Mac, each with a folder of its own.
@MainActor
private final class TwoMacs {
    let from: Keep
    let to: Keep
    let machine: Machine
    /// A disk of 40 pieces with data here and there, and holes.
    let disk: Data

    init(_ name: String) throws {
        from = try Keep("\(name)-from")
        to = try Keep("\(name)-to")
        let file = from.disks.appendingPathComponent("a.img")
        var bytes = Data(count: piece * 40 + 100)
        for at in [0, 3, 4, 17, 39] {
            bytes.replaceSubrange(at * piece..<at * piece + 100, with: (0..<100).map { _ in UInt8.random(in: 1...255) })
        }
        bytes[bytes.count - 1] = 7
        disk = bytes
        try bytes.write(to: file)
        try Data("nvram".utf8).write(to: URL(fileURLWithPath: file.path + ".nvram"))
        var machine = Machine(name: "Debian", system: .linux, disk: file.path)
        try from.add(machine)
        self.machine = machine
    }

    struct Outcome {
        var sender: Error?
        var receiver: Error?
    }

    /// One try: the receiver starts the machine as soon as it has it.
    @discardableResult
    func send(
        code: String = "123456", typed: String = "123456", cutSender: Int? = nil, cutReceiver: Int? = nil,
        from sender: TransferHost = host(), to receiver: TransferHost = host(), shutDown: Bool = true,
        start: Bool = true, leave: Bool = true, warned: ((String) -> Void)? = nil, asked: (() -> Void)? = nil
    ) async throws -> Outcome {
        let (one, two) = try await loopback()
        one.cutAfter = cutSender
        two.cutAfter = cutReceiver
        let receiving = Task { @MainActor [to] () -> Error? in
            do {
                try await to.library.receiveMachine(
                    over: two, code: code, host: receiver, progress: { _ in },
                    arrived: { id in
                        if start { to.library.noteTransferRun(id, status: 0) }
                    }, every: .milliseconds(5))
                return nil
            } catch {
                return error
            }
        }
        var outcome = Outcome()
        do {
            try await from.library.sendMachine(
                machine.id, over: one, code: typed, host: sender, piece: piece,
                leaveBehind: {
                    warned?($0)
                    return leave
                },
                shutDown: { _ in
                    asked?()
                    return shutDown
                }, progress: { _ in },
                // Nothing will start it, so the connection is closed rather than waited on.
                sent: { _ in if !start { one.close() } })
        } catch {
            outcome.sender = error
        }
        outcome.receiver = await receiving.value
        return outcome
    }

    /// Whether the original is as it was.
    var originalIsWhole: Bool {
        (try? Data(contentsOf: URL(fileURLWithPath: machine.disk))) == disk && from.listed(machine) == machine
    }

    /// The copy, if one is listed, which then has to be whole.
    func copy() throws -> Machine? {
        #expect(to.library.machines.count <= 1)
        guard let copy = to.library.machines.first else { return nil }
        #expect(try Data(contentsOf: URL(fileURLWithPath: copy.disk)) == disk)
        #expect(to.read(copy.disk + ".nvram") == "nvram")
        return copy
    }

    func discardCopy() {
        to.library.machines = []
        to.library.save()
        try? FileManager.default.removeItem(at: to.disks)
        try? FileManager.default.removeItem(at: to.library.folder.appendingPathComponent("transfers.json"))
    }
}

@MainActor @Suite(.serialized) struct TransferTests {
    /// A link that cannot be made (nobody listens on port 1) ends its test, which waited for ever for the listener to be
    /// handed it.
    @Test(.timeLimit(.minutes(1))) func aLinkThatCannotBeMadeDoesNotHoldATest() async throws {
        await #expect(throws: TransferError.lost) { _ = try await loopback(to: 1) }
        let (one, two) = try await loopback()
        try await one.send(Data("hello".utf8))
        #expect(try await two.receive(most: 5) == Data("hello".utf8))
        one.close()
        two.close()
    }

    /// The other Mac may take up to an hour to answer, but one that is gone is not waited for that long.
    @Test func aMacThatIsGoneIsNoticedInTwoMinutes() throws {
        let transport = TransferLink.parameters.defaultProtocolStack.transportProtocol
        let tcp = try #require(transport as? NWProtocolTCP.Options)
        #expect(tcp.enableKeepalive)
        #expect(tcp.keepaliveIdle + tcp.keepaliveInterval * tcp.keepaliveCount == 120)
    }

    @Test func aMachineGoesAndTheOriginalStaysMarkedUntilItHasStarted() async throws {
        let macs = try TwoMacs("goes")
        // A folder of this Mac's, which stays behind.
        macs.from.library.machines[0].share = "/Users/somebody/private"
        let outcome = try await macs.send(start: false)
        #expect(outcome.sender == nil)
        let copy = try #require(try macs.copy())
        #expect(copy.id != macs.machine.id && copy.share == nil && copy.name == "Debian")
        #expect(macs.from.library.machines[0].share == "/Users/somebody/private")
        #expect(try Data(contentsOf: URL(fileURLWithPath: macs.machine.disk)) == macs.disk)
        #expect(macs.from.library.sentMark(of: macs.machine.id)?.started == false)
        #expect(macs.to.library.unfinishedTransfers.isEmpty)
        // Sent again once it has been started there: nothing goes again, and the mark says so.
        macs.to.library.noteTransferRun(copy.id, status: 0)
        let again = try await macs.send()
        #expect(again.sender == nil && macs.to.library.machines.count == 1)
        #expect(macs.from.library.sentMark(of: macs.machine.id)?.started == true)
    }

    @Test func aCopyThatFailedToStartDoesNotCountAsStarted() async throws {
        let macs = try TwoMacs("failed")
        _ = try await macs.send(start: false)
        let copy = try #require(macs.to.library.machines.first)
        // The engine refuses at once.
        macs.to.library.markStarted(copy.id)
        macs.to.library.since[copy.id] = .now
        macs.to.library.ended(copy.id, status: 1)
        _ = try await macs.send(start: false)
        #expect(macs.from.library.sentMark(of: macs.machine.id)?.started == false)
        // One that was up for a while did start, however it ended.
        macs.to.library.since[copy.id] = .now - 60
        macs.to.library.ended(copy.id, status: 1)
        _ = try await macs.send(start: false)
        #expect(macs.from.library.sentMark(of: macs.machine.id)?.started == true)
    }

    @Test func theOriginalDoesNotStartBesideTheCopyWithoutAsking() async throws {
        let macs = try TwoMacs("twice")
        _ = try await macs.send(start: false)
        // A library that can start a machine, with a stand-in for the engine.
        for path in ["target/release/notvm", "artifacts/notvm-efi.fd"] {
            let file = macs.from.folder.appendingPathComponent(path)
            try FileManager.default.createDirectory(
                at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data("#!/bin/sh\nexit 0\n".utf8).write(to: file)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        }
        setenv("NOTVM_LIBRARY", macs.from.library.folder.path, 1)
        setenv("NOTVM_ROOT", macs.from.folder.path, 1)
        let library = Library()
        unsetenv("NOTVM_ROOT")
        var asked: [String] = []
        library.confirmSentStart = {
            asked.append($0)
            return false
        }
        #expect(!library.start(macs.machine))
        #expect(asked.count == 1 && asked[0].contains("Other Mac"))
        // Nobody to ask: refused, and the reason is what is said.
        #expect(!library.start(macs.machine, unattended: true))
        #expect(asked.count == 1 && library.problem == asked[0])
        #expect(library.sentMark(of: macs.machine.id) != nil)
        library.confirmSentStart = { _ in true }
        #expect(library.start(macs.machine))
        #expect(library.sentMark(of: macs.machine.id) == nil)
    }

    @Test func whatStaysBehindIsSaidBeforeAnythingGoes() async throws {
        let macs = try TwoMacs("behind")
        // A second disk that the library does not keep.
        let second = try macs.from.file("elsewhere.img")
        macs.from.library.machines[0].secondDisk = second.path
        var said = ""
        let outcome = try await macs.send(leave: false, warned: { said = $0 })
        #expect(said.contains("elsewhere.img") && outcome.sender != nil)
        #expect(try macs.copy() == nil && macs.from.library.sentMark(of: macs.machine.id) == nil)
        let agreed = try await macs.send(start: false)
        #expect(agreed.sender == nil && macs.to.library.machines.first?.secondDisk == nil)
    }

    /// A piece said to be empty over one that is not: the rest of the file stays as it was.
    @Test func anEmptyPieceOverDataLeavesZeros() throws {
        let keep = try Keep("punch")
        let file = keep.folder.appendingPathComponent("f")
        try Data(repeating: 5, count: 100_000).write(to: file)
        try TransferFiles.Sink(file).write(nil, length: 30_000, at: 5_000)
        var expected = Data(repeating: 5, count: 100_000)
        expected.replaceSubrange(5_000..<35_000, with: Data(count: 30_000))
        #expect(try Data(contentsOf: file) == expected)
    }

    /// APFS keeps empty parts out of a large file only, so this one is large.
    @Test func theEmptyPartsOfADiskStayEmpty() async throws {
        let macs = try TwoMacs("sparse")
        let handle = try FileHandle(forWritingTo: URL(fileURLWithPath: macs.machine.disk))
        try handle.truncate(atOffset: 0)
        try handle.truncate(atOffset: 256 << 20)
        try handle.seek(toOffset: 100 << 20)
        try handle.write(contentsOf: Data(repeating: 9, count: 1000))
        try handle.close()
        let outcome = try await macs.send()
        #expect(outcome.sender == nil && outcome.receiver == nil)
        let copy = try #require(macs.to.library.machines.first)
        var found = stat()
        #expect(stat(copy.disk, &found) == 0 && found.st_size == 256 << 20 && found.st_blocks * 512 < 32 << 20)
        #expect(FileManager.default.contentsEqual(atPath: copy.disk, andPath: macs.machine.disk))
    }

    @Test func theSenderHearsThatItStarted() async throws {
        let macs = try TwoMacs("started")
        let outcome = try await macs.send()
        #expect(outcome.sender == nil && outcome.receiver == nil)
        #expect(macs.from.library.sentMark(of: macs.machine.id)?.started == true)
    }

    @Test func aWrongCodeSendsNothing() async throws {
        let macs = try TwoMacs("code")
        for typed in ["123457", "023456", "999999"] {
            let outcome = try await macs.send(typed: typed)
            #expect(outcome.sender as? TransferError == .wrongCode)
            #expect(outcome.receiver as? TransferError == .wrongCode)
        }
        #expect(try macs.copy() == nil && macs.originalIsWhole)
        #expect(macs.from.library.sentMark(of: macs.machine.id) == nil)
        #expect(macs.from.library.activity.isEmpty)
    }

    /// Either side's connection dies after any number of frames, with nothing kept from the try before.
    @Test(arguments: [true, false]) func killedAtEveryStepWithNothingThere(senderDies: Bool) async throws {
        let macs = try TwoMacs("killed-\(senderDies)")
        var cut = 0
        while true {
            cut += 1
            try #require(cut < 300)
            let outcome = try await macs.send(
                cutSender: senderDies ? cut : nil, cutReceiver: senderDies ? nil : cut)
            #expect(macs.originalIsWhole)
            // Whatever is listed is whole.
            let copy = try macs.copy()
            #expect(macs.from.library.activity.isEmpty)
            if outcome.sender == nil && outcome.receiver == nil && copy != nil { break }
            if macs.from.library.sentMark(of: macs.machine.id) != nil { #expect(copy != nil) }
            macs.discardCopy()
            macs.from.library.forgetSentMark(of: macs.machine.id)
        }
        // Pairing alone is more frames than this.
        #expect(cut > 80)
    }

    /// The same, but each try goes on from what the one before left.
    @Test func killedAgainAndAgainItGoesOnAndArrives() async throws {
        let macs = try TwoMacs("resume")
        var tries = 0
        // 82 frames of pairing, 2 of greetings, and then room for only 2 pieces.
        var outcome = try await macs.send(cutSender: 87)
        #expect(outcome.sender != nil)
        while outcome.sender != nil {
            tries += 1
            try #require(tries < 20)
            #expect(macs.originalIsWhole)
            // Either nothing is listed and what came is kept, or the machine is whole there and only the word of it
            // did not get back.
            let arrived = try macs.copy() != nil
            #expect(macs.to.library.unfinishedTransfers.count == (arrived ? 0 : 1))
            outcome = try await macs.send(cutSender: 87)
        }
        // It could not have got there in one go of that length, and not at all if each began afresh.
        #expect(tries >= 1 && tries < 10)
        #expect(try macs.copy() != nil)
    }

    /// Going on, the sender reads through what is there already and has no piece to send for a long time.
    @Test func aLongSilentStretchOfAResumeIsNotTakenForALostMac() async throws {
        let macs = try TwoMacs("quiet")
        let whole = piece * 30
        let bytes = Data((0..<whole).map { UInt8(truncatingIfNeeded: $0 / 251 + 1) })
        try bytes.write(to: URL(fileURLWithPath: macs.machine.disk))
        // All but the last pieces get there.
        _ = try await macs.send(cutSender: 82 + 2 + 28)
        let (one, two) = try await loopback()
        let receiving = Task { @MainActor () -> Error? in
            do {
                try await macs.to.library.receiveMachine(
                    over: two, code: "123456", progress: { _ in }, every: .milliseconds(5), quiet: 1)
                return nil
            } catch { return error }
        }
        try await macs.from.library.sendMachine(
            macs.machine.id, over: one, code: "123456", piece: piece, keepAlive: .milliseconds(100),
            shutDown: { _ in true },
            // Stands for a slow drive: 2 s and more in all with no piece to send.
            progress: { _ in Thread.sleep(forTimeInterval: 0.08) },
            sent: { _ in one.close() })
        _ = await receiving.value
        #expect(macs.to.library.machines.count == 1)
    }

    @Test func whatArrivedIsCheckedAgainstWhatIsSentNow() async throws {
        let macs = try TwoMacs("changed")
        _ = try await macs.send(cutSender: 87)
        let folder = try #require(macs.to.library.unfinishedTransfers.first)
        // Something on the receiving drive goes wrong in between.
        let handle = try FileHandle(forWritingTo: folder.appendingPathComponent("disk"))
        try handle.write(contentsOf: Data("rot".utf8))
        try handle.close()
        let outcome = try await macs.send()
        #expect(outcome.sender == nil && outcome.receiver == nil)
        #expect(try macs.copy() != nil)
    }

    @Test func aSavedStateGoesOnlyToTheSameChipAndVersion() async throws {
        let macs = try TwoMacs("state")
        let state = Data("memory".utf8)
        try state.write(to: URL(fileURLWithPath: macs.machine.disk + ".suspend"))
        var asked = 0
        // Refused: nothing goes.
        var outcome = try await macs.send(to: host("Apple M4"), shutDown: false, asked: { asked += 1 })
        #expect(asked == 1 && outcome.sender != nil)
        #expect(try macs.copy() == nil)
        // Offered shut down: it goes without the state.
        outcome = try await macs.send(to: host("Apple M1", "1.3.0"), asked: { asked += 1 })
        #expect(asked == 2 && outcome.sender == nil)
        var copy = try #require(try macs.copy())
        #expect(!macs.to.library.isSuspended(copy))
        macs.discardCopy()
        // The same: it goes with it, and the disk is as old as the original, which the state is checked against.
        outcome = try await macs.send(start: false, asked: { asked += 1 })
        #expect(asked == 2 && outcome.sender == nil)
        copy = try #require(try macs.copy())
        #expect(macs.to.read(copy.disk + ".suspend") == "memory")
        var here = stat()
        var there = stat()
        #expect(stat(macs.machine.disk, &here) == 0 && stat(copy.disk, &there) == 0)
        #expect(here.st_mtimespec.tv_sec == there.st_mtimespec.tv_sec)
        #expect(here.st_mtimespec.tv_nsec == there.st_mtimespec.tv_nsec)
        // With a shared folder, which stays behind, the hardware over there is another and the state is no use.
        macs.discardCopy()
        macs.from.library.machines[0].share = "/tmp"
        _ = try await macs.send(shutDown: false, start: false, asked: { asked += 1 })
        let none = try macs.copy()
        #expect(asked == 3 && none == nil)
    }

    /// Hardware that the arguments do not show, or that differs from the run which was suspended.
    @Test func aSavedStateStaysWhereTheHardwareWouldBeAnother() async throws {
        let macs = try TwoMacs("hardware")
        try Data("memory".utf8).write(to: URL(fileURLWithPath: macs.machine.disk + ".suspend"))
        var asked = 0
        // Names typed by hand are not carried.
        var identity = Identity()
        identity.serial = "PF0ABCDE"
        identity.disk = "My Disk"
        macs.from.library.machines[0].identity = identity
        _ = try await macs.send(shutDown: false, asked: { asked += 1 })
        #expect(asked == 1)
        // Another number of processors than the run that was suspended had.
        macs.from.library.machines[0].identity = nil
        macs.from.library.machines[0].cpus = 2
        let state = macs.machine.disk + ".suspend"
        try FileManager.default.removeItem(atPath: state)
        macs.from.library.noteLaunch(of: macs.from.library.machines[0])
        try Data("memory".utf8).write(to: URL(fileURLWithPath: state))
        macs.from.library.machines[0].cpus = 3
        _ = try await macs.send(shutDown: false, asked: { asked += 1 })
        #expect(asked == 2)
        #expect(try macs.copy() == nil)
        // A card or more processors chosen on the setup screen, which the other Mac does not keep.
        macs.from.library.machines[0].cpus = 2
        for choice in ["nic = \"virtio\"", "nic = \"usb\"", "cpus = 100"] {
            try Data("\(choice)\n".utf8).write(to: URL(fileURLWithPath: macs.machine.disk + ".setup"))
            _ = try await macs.send(shutDown: false, asked: { asked += 1 })
        }
        #expect(asked == 5)
        #expect(try macs.copy() == nil)
        // What it keeps as it is does not hold the state back.
        try Data("nic = \"none\"\ncpus = 2\n".utf8).write(to: URL(fileURLWithPath: macs.machine.disk + ".setup"))
        _ = try await macs.send(shutDown: false, asked: { asked += 1 })
        #expect(asked == 5)
        #expect(FileManager.default.fileExists(atPath: try #require(try macs.copy()).disk + ".suspend"))
    }

    /// A receiver that does not know the code and says whatever it likes gets nothing of the machine.
    @Test func aReceiverThatDoesNotKnowTheCodeGetsNothing() async throws {
        let macs = try TwoMacs("fake")
        let (one, two) = try await loopback()
        let fake = Task { () -> Int in
            let hello = try await two.receive(most: 64)
            var mine = hello.dropLast(32)
            mine.append(Curve25519.KeyAgreement.PrivateKey().publicKey.rawRepresentation)
            try await two.send(Data(mine))
            _ = try await two.receive(most: 32)
            try await two.send(Data(count: 32))
            _ = try await two.receive(most: 16)
            try await two.send(Data(count: 16))
            var after = 0
            while (try? await two.receive(most: 1 << 20)) != nil { after += 1 }
            return after
        }
        await #expect(throws: TransferError.wrongCode) {
            try await macs.from.library.sendMachine(
                macs.machine.id, over: one, code: "123456", piece: piece, shutDown: { _ in true }, progress: { _ in })
        }
        #expect(try await fake.value == 0)
        #expect(macs.originalIsWhole && macs.from.library.sentMark(of: macs.machine.id) == nil)
    }

    /// A false receiver learns the first bit even when its own guess is wrong, and then hangs up. The code is used
    /// from then on: typed again it would give away one more bit each time.
    @Test func aCodeIsUsedOnceTheFirstBitIsOpened() async throws {
        let macs = try TwoMacs("burnt")
        let (one, two) = try await loopback()
        let fake = Task {
            let hello = try await two.receive(most: 64)
            var mine = hello.dropLast(32)
            mine.append(Curve25519.KeyAgreement.PrivateKey().publicKey.rawRepresentation)
            try await two.send(Data(mine))
            _ = try await two.receive(most: 32)
            try await two.send(Data(count: 32))
            _ = try await two.receive(most: 16)
            two.close()
        }
        var used = 0
        await #expect(throws: TransferError.lost) {
            try await macs.from.library.sendMachine(
                macs.machine.id, over: one, code: "123456", piece: piece, shutDown: { _ in true }, progress: { _ in },
                used: { used += 1 })
        }
        _ = await fake.result
        #expect(used == 1)
    }

    /// Somebody between the two with keys of his own, who passes everything else on, is found out at once.
    @Test func somebodyInTheMiddleIsFoundOut() async throws {
        let macs = try TwoMacs("middle")
        let (one, near) = try await loopback()
        let (far, two) = try await loopback()
        let middle = Task {
            func pass(_ from: TransferLink, _ to: TransferLink, key: Bool = false) async throws {
                var frame = try await from.receive(most: 1 << 20, timeout: 5)
                if key { frame = frame.dropLast(32) + Curve25519.KeyAgreement.PrivateKey().publicKey.rawRepresentation }
                try await to.send(Data(frame))
            }
            try await pass(near, far, key: true)
            try await pass(far, near, key: true)
            while true {
                try await pass(near, far)
                try await pass(far, near)
                try await pass(near, far)
                try await pass(far, near)
            }
        }
        let receiving = Task { @MainActor () -> Error? in
            do {
                try await macs.to.library.receiveMachine(over: two, code: "123456", progress: { _ in })
                return nil
            } catch { return error }
        }
        await #expect(throws: TransferError.wrongCode) {
            try await macs.from.library.sendMachine(
                macs.machine.id, over: one, code: "123456", piece: piece, shutDown: { _ in true }, progress: { _ in })
        }
        #expect(await receiving.value as? TransferError == .wrongCode)
        _ = await middle.result
        near.close()
        far.close()
        #expect(try macs.copy() == nil)
    }

    /// What a sender that knows the code, or one that does not, can make the receiver do.
    @Test func aHostileSenderIsRefused() async throws {
        let macs = try TwoMacs("hostile")
        let settings = try JSONEncoder().encode(Machine(name: "x", system: .linux, disk: "/etc/passwd"))
        let good = TransferOffer(
            id: UUID().uuidString, stamp: Data(),
            settings: settings, files: [.init(role: "disk", size: 20000, held: 20000, seconds: 0, nanoseconds: 0)],
            piece: piece)
        func offer(_ change: (inout TransferOffer) -> Void) -> TransferOffer {
            var offer = good
            change(&offer)
            return offer
        }
        let bad = [
            offer { $0.id = "../../escape" },
            offer { $0.files[0].role = "../disk" },
            offer { $0.files.append(.init(role: "disk.sh", size: 1, held: 1, seconds: 0, nanoseconds: 0)) },
            offer { $0.files.append($0.files[0]) },
            offer { $0.files[0].role = "disk.nvram" },
            offer { $0.files[0].size = -1 },
            offer { $0.files[0].size = .max },
            offer { $0.files[0].held = .max },
            offer { $0.piece = 1 },
            offer { $0.piece = 1 << 30 },
        ]
        for offer in bad { #expect(Library.whyOfferIsNonsense(offer)) }
        #expect(!Library.whyOfferIsNonsense(good))

        /// Run a sender of its own making against a receiver, and say how the receiver ended.
        func receive(_ send: @escaping (TransferLink) async throws -> Void) async throws -> Error? {
            let (one, two) = try await loopback()
            let sending = Task {
                try await send(one)
                one.close()
            }
            var ended: Error?
            do {
                try await macs.to.library.receiveMachine(
                    over: two, code: "123456", progress: { _ in }, every: .milliseconds(5))
            } catch {
                ended = error
            }
            _ = await sending.result
            #expect(try macs.copy() == nil)
            return ended
        }
        func paired(_ link: TransferLink, _ offer: TransferOffer) async throws {
            try await TransferPairing.initiate(link, code: "123456")
            _ = try await link.receive(most: 4096)
            try await link.send(JSONEncoder().encode(offer))
            _ = try await link.receive(most: 1 << 20)
        }
        func frame(_ file: UInt8, _ offset: UInt64, _ bytes: Int) -> Data {
            var big = offset.bigEndian
            return Data([file, 0]) + Data(bytes: &big, count: 8) + Data(repeating: 1, count: bytes)
        }
        // Not paired at all.
        var ended = try await receive { try await $0.send(Data("GET / HTTP/1.1\r\n\r\n".utf8)) }
        #expect(ended as? TransferError == .nonsense)
        ended = try await receive { try await $0.send(Data(count: 5000)) }
        #expect(ended as? TransferError == .nonsense)
        // Paired, and then not to be believed.
        for bytes in [
            frame(1, 0, piece), frame(0, 1, piece), frame(0, 1 << 40, piece), frame(0, 0, piece + 1),
            frame(0, 0, 3), frame(0, 16384, piece), Data([0]), Data(),
        ] {
            ended = try await receive { link in
                try await paired(link, offer { $0.id = UUID().uuidString })
                try await link.send(bytes)
            }
            #expect(ended as? TransferError == .nonsense, "\(bytes.count)")
        }
        // Said to hold nothing, and then sends without end: stopped at what was said.
        ended = try await receive { link in
            try await paired(link, offer {
                $0.id = UUID().uuidString
                $0.files[0].size = 1 << 30
                $0.files[0].held = 0
                $0.piece = 8 << 20
            })
            for at in 0..<20 { try await link.send(frame(0, UInt64(at) << 23, 8 << 20), timeout: 2) }
        }
        #expect(ended as? TransferError == .nonsense)
        let written = macs.to.library.unfinishedTransfers.reduce(Int64(0)) {
            $0 + CopyRoom.bytes([$1.appendingPathComponent("disk").path], held: true)
        }
        #expect(written <= 80 << 20)
        macs.to.library.discardUnfinishedTransfers()
        // The last piece first, so that the file has its length, and then pieces said to be empty, ten bytes each.
        ended = try await receive { link in
            try await paired(link, offer {
                $0.id = UUID().uuidString
                $0.files[0].size = 600 << 20
                $0.files[0].held = 0
                $0.piece = 8 << 20
            })
            try await link.send(frame(0, 74 << 23, 8 << 20))
            for at in 0..<74 {
                var big = UInt64(at << 23).bigEndian
                try await link.send(Data([0, 1]) + Data(bytes: &big, count: 8))
            }
        }
        #expect(ended != nil)
        let filled = macs.to.library.unfinishedTransfers.reduce(Int64(0)) {
            $0 + CopyRoom.bytes([$1.appendingPathComponent("disk").path], held: true)
        }
        #expect(filled <= 32 << 20)
        macs.to.library.discardUnfinishedTransfers()
        // More than there is room for is refused before anything is written.
        ended = try await receive { link in
            try await paired(link, offer {
                $0.id = UUID().uuidString
                $0.files[0].size = 1 << 41
                $0.files[0].held = 1 << 41
                $0.piece = 8 << 20
            })
        }
        #expect((ended as? TransferError) != .nonsense && ended != nil)
        // The wrong checksum at the end.
        ended = try await receive { link in
            try await paired(link, offer { $0.id = UUID().uuidString })
            try await link.send(Data([255]) + Data(#"{"digests":{"disk":"AAAA"}}"#.utf8))
            _ = try await link.receive(most: 4096)
        }
        #expect(ended is TransferError)
        #expect(!FileManager.default.fileExists(atPath: macs.to.folder.appendingPathComponent("escape").path))
    }

    @Test func aMachineThatRunsOrIsBusyIsNotSent() async throws {
        let macs = try TwoMacs("busy")
        macs.from.library.activity[macs.machine.id] = "Exporting…"
        let outcome = try await macs.send()
        #expect(outcome.sender != nil)
        #expect(try macs.copy() == nil)
    }

    @Test func codesAreTakenAsTheyAreShown() {
        #expect(TransferPairing.code(from: " 123 456 ") == "123456")
        #expect(TransferPairing.code(from: "12345") == nil)
        #expect(TransferPairing.code(from: "12345a") == nil)
        #expect(TransferPairing.code(from: "١٢٣٤٥٦") == nil)
        #expect(TransferPairing.newCode().count == 6)
    }
}
