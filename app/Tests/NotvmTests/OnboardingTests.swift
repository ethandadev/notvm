import Foundation
import Testing

@testable import Notvm

/// A library in a folder of its own, so that nothing of the user's is read, written or started.
@MainActor private func scratchLibrary(_ name: String) -> (Library, URL) {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("\(name)-\(UUID().uuidString)")
    setenv("NOTVM_LIBRARY", dir.path, 1)
    return (Library(), dir)
}

@Test @MainActor func aNewMachinePassesForTheChosenLaptopUnlessItIsAMac() throws {
    let (library, dir) = scratchLibrary("model")
    defer { try? FileManager.default.removeItem(at: dir) }
    for system in [Machine.System.linux, .windows, .custom] {
        let id = try #require(library.create(name: "m", system: system, gigabytes: 1, installer: nil, model: "Dell XPS 15"))
        #expect(library.machines.first { $0.id == id }?.identity == Identity(model: "Dell XPS 15"), "\(system)")
    }
    let mac = try #require(library.create(name: "m", system: .macos, gigabytes: 1, installer: nil, model: "Dell XPS 15"))
    #expect(library.machines.first { $0.id == mac }?.identity == nil)
    // The ThinkPad, chosen as nothing, makes machines exactly as before.
    let plain = try #require(library.create(name: "m", system: .linux, gigabytes: 1, installer: nil, model: nil))
    #expect(library.machines.first { $0.id == plain }?.identity == nil)
}

@Test @MainActor func aDiskAddedAsItIsKeepsItsOwnNames() throws {
    let (library, dir) = scratchLibrary("adddisk")
    defer { try? FileManager.default.removeItem(at: dir) }
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let disk = dir.appendingPathComponent("old.img")
    try Data(count: 4).write(to: disk)
    let id = try #require(library.add(disk: disk))
    #expect(library.machines.first { $0.id == id }?.identity == nil)
}

@Test func onlyAKnownLaptopIsANewMachinesModel() {
    #expect(Settings.knownModel("") == nil)
    #expect(Settings.knownModel(nil) == nil)
    #expect(Settings.knownModel("Commodore 64") == nil)
    for model in Model.all { #expect(Settings.knownModel(model.id) == model.id) }
}

@Test @MainActor func theWelcomesInstallerIsGivenOnlyToTheFirstForm() {
    let (library, dir) = scratchLibrary("preset")
    defer { try? FileManager.default.removeItem(at: dir) }
    library.preferredInstaller = Installer.all[0].id
    #expect(library.takePreferredInstaller() == Installer.all[0].id)
    #expect(library.preferredInstaller == nil)
    #expect(library.takePreferredInstaller() == nil)
}
