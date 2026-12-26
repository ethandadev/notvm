import Testing

@testable import Notvm

@MainActor
@Test func machineDetailsNameNoMachineAndNoPath() {
    var machine = Machine(name: "Secret", system: .linux, disk: "/Users/someone/secret.img")
    machine.cpus = 3
    machine.memoryGB = 5
    let lines = Support.machineDetails(machine, info: ["CFBundleShortVersionString": "9.9"])
        .split(separator: "\n").map(String.init)
    #expect(lines.count == 5)
    #expect(lines.first?.hasPrefix("notvm 9.9") == true)
    #expect(lines[1].hasPrefix("Mac model: "))
    #expect(Array(lines.suffix(3)) == ["System: \(Machine.System.linux.rawValue)", "Cores: 3", "Memory: 5 GB"])
    #expect(!lines.joined().lowercased().contains("secret"))
}
