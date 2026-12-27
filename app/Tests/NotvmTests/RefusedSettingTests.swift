import AppKit
import Testing

@testable import Notvm

@MainActor @Test func aSettingThatKeepsAMachineFromStartingIsNamed() {
    var machine = Machine(name: "m", system: .linux, disk: "d")
    (machine.width, machine.height) = (3456, 2234)
    func of(_ option: String) -> RefusedSetting? {
        RefusedSetting.of(Library.reason(in: "notvm: \(option) is not an option, or what follows it is not something it takes"),
                          in: machine)
    }
    #expect(of("--screen")?.message == "Resolution: 3456 × 2234 is not a size this machine can start with.")
    #expect(of("--screen")?.tab == .display)
    #expect(of("--cpus")?.tab == .hardware)
    #expect(of("--net-up")?.tab == .network)
    #expect(of("--pointer")?.tab == .input)
    // These two are refused with words of their own, once the options have been read.
    func said(_ words: String) -> RefusedSetting? { RefusedSetting.of(Library.reason(in: "notvm: " + words), in: machine) }
    #expect(said("--cpus takes 1 to 64 on this Mac, not 999")?.message.hasPrefix("Processor cores: ") == true)
    #expect(said("--mem is in MiB, and takes 128 or more")?.message.hasPrefix("Memory: ") == true)
    for unknown in ["--brand-new", "--firmware"] { #expect(of(unknown) == nil) }
    #expect(RefusedSetting.of("The disk could not be written to.", in: machine) == nil)
    machine.advanced.options = "--screen 1x1"
    #expect(of("--screen")?.tab == .advanced)
    #expect(of("--screen")?.message.hasPrefix("More options: “--screen”") == true)
}

@MainActor @Suite(.serialized) struct RefusedSettingRunTests {
    @Test func oneThatStopsAtOnceOverASettingNamesItAndOffersASafeStart() async throws {
        let engine = try Engine("safe-refused",
                                words: "notvm: --screen is not an option, or what follows it is not something it takes",
                                status: 2)
        let machine = try engine.add("One") { $0.width = 3456; $0.height = 2234 }
        #expect(engine.library.start(machine))
        try await until("it to say so") { engine.library.problem != nil }
        #expect(engine.library.problemTitle == "Cannot start “One”")
        #expect(engine.library.problem == "Resolution: 3456 × 2234 is not a size this machine can start with.")
        #expect(engine.library.problemSetting?.button == "Open Display Settings")
        #expect(engine.library.problemSafeStart == machine.id)
        #expect(engine.library.offeredLog == nil)
        engine.library.problem = nil
        #expect(engine.library.problemSetting == nil && engine.library.problemSafeStart == nil)
    }
}
