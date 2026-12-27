import Foundation
import Testing

@testable import Notvm

@Test func theAnswerToVolumeSaysHowLoudAMachineIs() {
    #expect(Control.volume(in: "volume 0") == 0)
    #expect(Control.volume(in: "volume 100") == 100)
    // An earlier notvm, one with no sound card, and figures that are none.
    for answer in ["unknown request", "this machine has no sound card", "volume", "volume 101", "volume -1", "volume x"] {
        #expect(Control.volume(in: answer) == nil, "\(answer)")
    }
}

/// What a machine was asked, in order.
private actor Asked {
    var requests: [String] = []
    func note(_ request: String) { if request.hasPrefix("volume") { requests.append(request) } }
}

@MainActor @Test func aVolumeIsSentKeptAndGivenToTheNextRun() async throws {
    let keep = try Keep("volume")
    let machine = try keep.add(Machine(name: "a", system: .linux, disk: try keep.file("a.img").path))
    let library = keep.library
    library.stillLife = true
    let asked = Asked()
    library.control = { _, request, _ in
        await asked.note(request)
        return "ok"
    }
    var status = try #require(Control.Status("running 4242 \(machine.disk)"))
    // One an earlier notvm runs: nothing is offered, and nothing asked of it.
    status.muted = false
    library.apply([machine.id: status])
    #expect(library.volume(of: machine.id) == nil)
    (status.pid, status.volume) = (4343, 100)
    library.apply([machine.id: status])
    #expect(library.volume(of: machine.id) == 100)
    await library.setVolume(40, of: machine.id)?.value
    #expect(library.volume(of: machine.id) == 40)
    #expect(keep.listed(machine)?.volume == 40)
    #expect(await asked.requests == ["volume 40"])
    // Another run starts at full and is given the kept one.
    (status.pid, status.volume) = (4444, 100)
    library.apply([machine.id: status])
    await library.volumes.sending[machine.id]?.value
    #expect(await asked.requests == ["volume 40", "volume 40"])
    // Back to full is kept as nothing.
    await library.setVolume(100, of: machine.id)?.value
    #expect(keep.listed(machine)?.volume == nil)
}

@MainActor @Test func aListWithAVolumeReadsAndOneWithoutStillDoes() throws {
    var machine = Machine(name: "a", system: .linux, disk: "/a.img")
    let without = try JSONEncoder().encode(machine)
    #expect(!String(decoding: without, as: UTF8.self).contains("volume"))
    #expect(try JSONDecoder().decode(Machine.self, from: without).volume == nil)
    machine.volume = 30
    #expect(try JSONDecoder().decode(Machine.self, from: JSONEncoder().encode(machine)).volume == 30)
}
