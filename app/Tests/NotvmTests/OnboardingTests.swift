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

@Test func theWelcomesStepsStopAtEitherEnd() {
    typealias Step = OnboardingView.Step
    #expect(Step.hello.moved(by: -1) == .hello)
    #expect(Step.ready.moved(by: 1) == .ready)
    #expect(Step.hello.moved(by: 1) == .system)
    #expect(Step.ready.moved(by: -1) == .habits)
    #expect(Step.allCases.count == 6)
}

@Test func everyChoiceNamesWhatItMakes() {
    for system in OnboardingView.systems {
        for pick in Pick.allCases {
            let title = OnboardingView.primaryTitle(system: system, pick: pick)
            #expect(title.hasPrefix("Make a"), "\(system) \(pick)")
            #expect(title.hasSuffix("Machine"), "\(system) \(pick)")
            #expect(!OnboardingView.needs(system: system, pick: pick).isEmpty, "\(system) \(pick)")
        }
    }
    #expect(OnboardingView.primaryTitle(system: .linux, pick: .ubuntu) == "Make an Ubuntu Machine")
    #expect(OnboardingView.primaryTitle(system: .linux, pick: .alpine) == "Make an Alpine Machine")
    #expect(OnboardingView.primaryTitle(system: .linux, pick: .arch) == "Make an Arch Linux Machine")
    #expect(Pick.arch.installer?.name.hasPrefix("Arch Linux ARM") == true)
}

@Test func everySummaryUsesTheRightArticle() {
    for chip in OnboardingView.chips {
        for system in OnboardingView.systems {
            for pick in Pick.choices(for: system) + [.ownImage] {
                let summary = OnboardingView.summary(chip: chip, system: system, pick: pick)
                #expect(summary.hasSuffix("."), "\(chip) \(system) \(pick)")
                let article = summary.split(separator: " ").first.map(String.init) ?? ""
                let next = summary.split(separator: " ").dropFirst().first.map(String.init) ?? ""
                let vowel = next.first.map { "AEIOU".contains($0) } ?? false
                #expect(article == (vowel ? "An" : "A"), "\(summary)")
            }
        }
    }
    #expect(OnboardingView.summary(chip: "", system: .linux, pick: .debian) == "A ThinkPad that runs Debian.")
    #expect(OnboardingView.summary(chip: "HP EliteBook 840", system: .windows, pick: .ownImage)
            == "An EliteBook that runs Windows 11.")
}

@Test func eachSystemOffersOnlyItsOwnInstallers() {
    for system in OnboardingView.systems {
        let choices = Pick.choices(for: system)
        #expect(Pick.standard(for: system) == choices.first ?? .ownImage)
        for pick in choices {
            if let installer = pick.installer {
                #expect(installer.system == system, "\(pick)")
                #expect(Pick(installerID: installer.id, system: system) == pick)
            }
        }
    }
    #expect(Pick(installerID: nil, system: .linux) == nil)
    #expect(Pick(installerID: "no such installer", system: .linux) == nil)
}

@Test func everyChipIsTheThinkPadOrAKnownLaptop() {
    #expect(OnboardingView.chips.first == "")
    for chip in OnboardingView.chips.dropFirst() {
        #expect(Model.all.contains { $0.id == chip }, "\(chip)")
    }
    #expect(Set(OnboardingView.chips.map(OnboardingView.chipTitle)).count == OnboardingView.chips.count)
}

@Test func theCardShowsTheNamesTheMachineReports() {
    for model in Model.all {
        let plate = Nameplate(model: model)
        func value(_ key: String) -> String? { model.profile.first { $0.0 == key }?.1 }
        #expect(plate.maker == value("manufacturer"))
        #expect(plate.board == value("board_product"))
        #expect(plate.bios == value("bios_version"))
        #expect(!plate.model.isEmpty && !plate.splash.isEmpty)
        #expect(Nameplate.forChip(model.id) == plate)
    }
    #expect(Nameplate.forChip("") == .thinkPad)
}

@Test func theThinkPadsNamesAreNotvmsOwn() throws {
    let source = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().appendingPathComponent("crates/notvm-core/src/smbios.rs")
    let text = try String(contentsOf: source, encoding: .utf8)
    // The firmware pads the version with a space before its last bracket, which the card leaves out.
    let unpadded = text.replacingOccurrences(of: " )", with: ")")
    let plate = Nameplate.thinkPad
    for name in [plate.maker, plate.model, plate.board, plate.bios] {
        #expect(unpadded.contains("\"\(name)\""), "\(name)")
    }
}

@Test func theStepMarksRiseOnlyWhenAButtonWouldCrowdThem() {
    // The footer is 680 points wide and the marks 87; Back and Not Now take about 140, and the longest English
    // button about 210.
    #expect(!FooterLayout.crowded(width: 680, leading: 140, marks: 87, trailing: 210))
    #expect(!FooterLayout.crowded(width: 680, leading: 140, marks: 87, trailing: 260))
    #expect(FooterLayout.crowded(width: 680, leading: 140, marks: 87, trailing: 300))
    #expect(FooterLayout.crowded(width: 680, leading: 300, marks: 87, trailing: 120))
}

@Test func aSkippedWelcomeOffersToGoOnWithWhatWasChosen() {
    #expect(OnboardingView.continuing(system: .linux, installerID: nil) == nil)
    let debian = Pick.debian.installer?.id
    #expect(OnboardingView.continuing(system: .linux, installerID: debian)?.contains("Debian") == true)
    #expect(OnboardingView.continuing(system: .windows, installerID: nil)?.contains("Windows") == true)
}

@Test func onlyASystemWithoutADownloadWaitsForAFile() {
    let withoutFile = Machine.System.allCases.flatMap { system in
        Pick.choices(for: system).filter { $0.installer == nil }.map { (system, $0) }
    }
    #expect(withoutFile.contains { $0.0 == .windows } && withoutFile.contains { $0.0 == .custom })
    #expect(Pick.debian.installer != nil && Pick.arch.installer != nil)
}

@Test func archIsSaidToBeAdvancedInAShortCaveat() {
    #expect(Pick.arch.title.contains("advanced"))
    #expect(OnboardingView.needs(system: .linux, pick: .arch).count < 130)
}

@Test @MainActor func theFirstImageIsGivenOnce() {
    let url = URL(fileURLWithPath: "/tmp/windows.iso")
    FirstImage.shared.url = url
    #expect(FirstImage.shared.take() == url)
    #expect(FirstImage.shared.take() == nil)
}
