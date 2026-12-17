import Foundation
import Testing

@testable import Notvm

@Test func anUntouchedIdentityWritesNoProfile() {
    #expect(Identity().profile(seed: UUID()) == nil)
    #expect(Identity(gpu: "Something").profile(seed: UUID()) == nil)
}

@Test func typedNamesCountOverTheModels() {
    let seed = UUID()
    let profile = Identity(model: "Dell XPS 15", maker: "Acme", product: "Rocket 9").profile(seed: seed)!
    #expect(profile.contains("manufacturer = \"Acme\""))
    #expect(!profile.contains("Dell Inc.\"\nproduct"))
    #expect(profile.contains("product_name = \"Rocket 9\""))
    #expect(profile.contains("bios_vendor = \"Dell Inc.\""))
    #expect(profile.contains("uuid = \"\(seed.uuidString)\""))
    #expect(profile.components(separatedBy: "product_name").count == 2)
}

@Test func namesCannotBreakOutOfTheirQuotes() {
    #expect(Identity.clean("a\"b'c\\d#e\nf é") == "abcdef")
    #expect(Identity.clean("   ") == nil)
    let line = Identity(gpu: "x'; rm -rf /; '", gpuMaker: "Intel").renameGraphics
    #expect(line.contains("force_gl_renderer=\"x; rm -rf /;\""))
    #expect(line.hasSuffix("| sudo tee -a /etc/environment"))
}

// An Arm laptop is named by `notvm` itself (laptops.rs): the app writes the profile's id and the machine's own UUID.
@Test func anArmLaptopWritesOnlyItsPresetAndTheMachinesUUID() throws {
    let seed = UUID()
    for laptop in Model.arm {
        let profile = try #require(Identity(model: laptop.id).profile(seed: seed))
        #expect(profile == "preset = \"\(laptop.preset!)\"\nuuid = \"\(seed.uuidString)\"\n")
    }
    // What is typed still counts over it; the ThinkPad-shaped serial numbers are not written for it.
    let typed = try #require(Identity(model: "Dell XPS 13 9345", serial: "ABC1234").profile(seed: seed))
    #expect(typed.contains("serial_number = \"ABC1234\""))
    #expect(!typed.contains("PF"))
}

@Test func theArmLaptopsAreOfferedAndTheIntelOnesStay() {
    #expect(Model.arm.map(\.id) == ["Surface Laptop 7", "ThinkPad T14s Gen 6", "Dell XPS 13 9345"])
    #expect(Model.all.prefix(4).map(\.id) == ["Dell XPS 15", "HP EliteBook 840", "ASUS Zenbook 14", "Framework Laptop 13"])
    // The id of an Intel laptop writes what it always wrote.
    let profile = Identity(model: "Dell XPS 15").profile(seed: UUID())!
    #expect(profile.contains("serial_number = \"PF") && !profile.contains("preset"))
    #expect(Settings.knownModel("Surface Laptop 7") == "Surface Laptop 7")
    #expect(Nameplate.forChip("ThinkPad T14s Gen 6").maker == "LENOVO")
    #expect(Nameplate.forChip("Surface Laptop 7").splash == "MICROSOFT")
}

@Test func windowsReadsTheLaptopsProcessorOnlyWhenToldTo() {
    func machine(_ system: Machine.System, _ model: String?, ask: Bool? = nil) -> Machine {
        var m = Machine(name: "m", system: system, disk: "/d")
        m.identity = model.map { Identity(model: $0) }
        m.armProcessorID = ask
        return m
    }
    func line(_ m: Machine) -> [String] { m.arguments(firmware: "f", capture: "c") }
    #expect(line(machine(.linux, "Dell XPS 13 9345")).contains("--midr"))
    #expect(!line(machine(.windows, "Dell XPS 13 9345")).contains("--midr"))
    #expect(line(machine(.windows, "Dell XPS 13 9345", ask: true)).contains("--midr"))
    #expect(!line(machine(.linux, "Dell XPS 15")).contains("--midr"))
    #expect(!line(machine(.linux, nil)).contains("--midr"))
}

@Test func anArmLaptopStartsWithItsOwnSizeCutToThisMac() {
    let size = Settings.newSize(for: "ThinkPad T14s Gen 6")
    #expect(size.cpus >= 1 && size.cpus <= min(12, ProcessInfo.processInfo.processorCount) || UserDefaults.standard.integer(forKey: Settings.cpus) != 0)
    #expect(size.memoryGB >= 1)
    // Any other laptop, and no laptop, are as they were.
    #expect(Settings.newSize(for: "Dell XPS 15") == (Settings.newCPUs, Settings.newMemory))
    #expect(Settings.newSize(for: nil) == (Settings.newCPUs, Settings.newMemory))
}
