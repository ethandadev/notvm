import Testing

@testable import Notvm

@Test func aNewMachineIsNamedForItsSystemAndNumberedWhenThatIsTaken() {
    #expect(MachineNaming.defaultName(base: "Debian", existing: []) == "Debian")
    #expect(MachineNaming.defaultName(base: "Debian", existing: ["Debian"]) == "Debian 2")
    #expect(MachineNaming.defaultName(base: "Debian", existing: ["Debian", "Debian 2", "Debian 4"]) == "Debian 3")
    // Case and stray spaces do not make a name different.
    #expect(MachineNaming.defaultName(base: " debian ", existing: ["DEBIAN "]) == "debian 2")
    #expect(MachineNaming.defaultName(base: "Linux", existing: ["Debian"]) == "Linux")
}

@Test func aNameIsTakenIfAMachineHasItIgnoringCase() {
    #expect(MachineNaming.isTaken("work", in: ["Work", "Play"]))
    #expect(MachineNaming.isTaken("  Play", in: ["Work", "Play"]))
    #expect(!MachineNaming.isTaken("Rest", in: ["Work", "Play"]))
    #expect(!MachineNaming.isTaken("   ", in: ["", "Play"]))
}
