import AppKit
import Testing

@testable import Notvm

/// A machine with everything the usual network carries turned on.
private func served() -> Machine {
    var machine = Machine(name: "a", system: .linux, disk: "/tmp/a.img")
    (machine.share, machine.helper, machine.printing, machine.printingOpens) = ("/tmp/share", true, true, true)
    (machine.downloadLimit, machine.uploadLimit) = (10, 5)
    machine.advanced.forward = "2222:22"
    (machine.advanced.startDate, machine.advanced.capture) = (Date(timeIntervalSince1970: 1_000_000_000), true)
    return machine
}

private func arguments(_ machine: Machine) -> [String] {
    machine.arguments(firmware: "/f", capture: "/c", lan: "/l/lan")
}

private let ofTheUsualNetwork = [
    "--web-share-ro", "--helper", "--printing", "--print-open", "--forward", "--net-down", "--net-up", "--block-ntp",
]

@Test func hostOnlyAddsOneOptionAndTakesNothingAway() {
    var machine = served()
    let usual = arguments(machine)
    #expect(ofTheUsualNetwork.allSatisfy(usual.contains))
    machine.reach = .hostOnly
    var alone = arguments(machine)
    let at = alone.firstIndex(of: "--host-only")
    #expect(at != nil)
    if let at { alone.remove(at: at) }
    #expect(alone == usual)
    #expect(machine.hasNetwork)
}

@Test func thePrivateNetworkLeavesOutWhatTheUsualOneCarries() {
    var machine = served()
    machine.reach = .machines
    let args = arguments(machine)
    #expect(args.firstIndex(of: "--vm-network").map { args[$0 + 1] } == "/l/lan")
    #expect(!ofTheUsualNetwork.contains(where: args.contains))
    // What is not the network's stays.
    #expect(args.contains("--share-ro") && args.contains("--pcap") && args.contains("--clock"))
    #expect(!machine.hasNetwork && machine.isConnected && !machine.canForwardPorts)
}

@Test func anUnpluggedMachineHasNoReach() {
    var machine = served()
    machine.offline = true
    for reach in Machine.Reach.allCases {
        machine.reach = reach
        let args = arguments(machine)
        #expect(!args.contains("--host-only") && !args.contains("--vm-network"))
    }
}

@Test func theNeighboursAreTheOthersOnThePrivateNetwork() {
    var one = Machine(name: "one", system: .linux, disk: "/tmp/1.img")
    one.reach = .machines
    var two = one, apart = one, unplugged = one
    (two.id, two.name) = (UUID(), "two")
    (apart.id, apart.reach) = (UUID(), .hostOnly)
    (unplugged.id, unplugged.offline) = (UUID(), true)
    #expect(one.neighbours(in: [one, two, apart, unplugged]) == ["two"])
}

@Test func aBridgedCommandLeavesOutWhatTheGatewayServes() {
    var machine = served()
    machine.reach = .machines
    let args = machine.arguments(firmware: "/f", capture: "/c", lan: "/l/lan", bridge: "en0")
    #expect(args.firstIndex(of: "--bridge").map { args[$0 + 1] } == "en0")
    for option in ["--sandbox", "--vm-network", "--host-only", "--web-share-ro", "--helper", "--printing", "--forward", "--block-ntp"] {
        #expect(!args.contains(option))
    }
    #expect(args.contains("--net-down") && args.contains("--share-ro"))
}

@MainActor @Test func theCommandCopiedForABridgeIsAnAdministrators() throws {
    let keep = try Keep("bridge")
    let machine = Machine(name: "a", system: .linux, disk: "/tmp/a.img")
    let pasteboard = NSPasteboard.withUniqueName()
    defer { pasteboard.releaseGlobally() }
    keep.library.copyCommandLine(machine, to: pasteboard, bridge: "en7")
    let copied = try #require(pasteboard.string(forType: .string))
    #expect(copied.hasPrefix("sudo ") && copied.contains("--bridge en7"))
}

@Test func theBridgeStartsOnTheConnectionInUse() {
    let interfaces = ["en4", "bridge0", "en0", "en1"]
    #expect(Machine.bridgeChoice(of: interfaces, primary: "en1") == "en1")
    // A VPN's interface is not in the list.
    #expect(Machine.bridgeChoice(of: interfaces, primary: "utun4") == "en0")
    #expect(Machine.bridgeChoice(of: interfaces, primary: nil) == "en0")
    #expect(Machine.bridgeChoice(of: ["en4", "en5"], primary: nil) == "en4")
    #expect(Machine.bridgeChoice(of: [], primary: "en0") == nil)
}
