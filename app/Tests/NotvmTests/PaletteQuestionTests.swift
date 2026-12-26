import Foundation
import SwiftUI
import Testing

@testable import Notvm

@Test(arguments: [
    "are you a vm", "Are You A VM?", "is this a vm", "is it a vm?", "am i a vm", "are you a virtual machine",
    "are you real", "is this real?!", "  are   you a V.M.  ", "àre yóu reál", "r u a vm", "are you actually a vm",
    "is this a real computer", "are you real or not", "am I in a virtual machine",
])
func theQuestionIsTold(_ words: String) {
    #expect(PaletteQuestion.asks(words))
}

@Test(arguments: [
    "", "vm", "real", "virtual machine", "are you", "are you a", "a vm", "new vm", "are you ready", "is this a video",
    "open are you a vm", "are you a vm settings", "start Are You A VM 2", "areyouavm", "are you really",
])
func nearMissesAreSearchesLikeAnyOther(_ words: String) {
    #expect(!PaletteQuestion.asks(words))
}

private func debian(_ system: Machine.System = .linux) -> Machine {
    Machine(name: "Debian", system: system, disk: "a.img")
}

@Test func theOpenMachineIsNamedThenARunningOneThenTheFirst() {
    let machines = [debian(), debian(), debian()]
    let running: Set = [machines[1].id]
    #expect(PaletteQuestion.machine(of: machines, open: machines[2], running: running) == machines[2])
    #expect(PaletteQuestion.machine(of: machines, open: nil, running: running) == machines[1])
    #expect(PaletteQuestion.machine(of: machines, open: nil, running: []) == machines[0])
    #expect(PaletteQuestion.machine(of: [], open: nil, running: []) == nil)
}

@Test func aMachineIsSaidToBeTheLaptopItIsToldItIs() {
    var machine = debian()
    #expect(PaletteQuestion.belief(of: machine)
        == "“Debian” thinks it’s a ThinkPad X1 Carbon, and it’s doing a great job.")
    machine.identity = Identity(model: "HP EliteBook 840")
    #expect(PaletteQuestion.belief(of: machine).contains("an HP EliteBook 840,"))
    machine.identity = Identity(model: "Dell XPS 15")
    #expect(PaletteQuestion.belief(of: machine).contains("a Dell XPS 15,"))
    machine.identity?.product = "Toughbook 40"
    #expect(PaletteQuestion.belief(of: machine).contains("a Toughbook 40,"))
}

@Test func aMachineWithNoModelToNameIsStillToldTheTruthAbout() {
    #expect(PaletteQuestion.belief(of: debian(.macos))
        == "“Debian” thinks it’s a Mac, and on a Mac it’s doing a great job.")
    var machine = debian()
    machine.advanced.profile = "mine.identity"
    #expect(PaletteQuestion.belief(of: machine) == "“Debian” thinks it’s a real laptop, and it’s doing a great job.")
}

@Test func aNameWithoutEndLeavesTheSentenceItsEnd() {
    var machine = debian()
    machine.name = String(repeating: "long ", count: 40)
    let said = PaletteQuestion.belief(of: machine)
    #expect(said.count < 140 && said.contains("…") && said.hasSuffix("doing a great job."))
}

/// The empty state is only reached with nothing found, so what is found for the question's own words wins.
@MainActor @Test func aMachineNamedAsTheQuestionIsStillFound() throws {
    let keep = try Keep("palette-question")
    try keep.add(Machine(name: "Are You A VM", system: .linux, disk: try keep.file("a.img").path))
    let all = PaletteCommand.all(in: keep.library, hooks: .init())
    #expect(PaletteQuestion.asks("are you a vm"))
    #expect(!PaletteCommand.shown(all, for: "are you a vm").isEmpty)
}

/// The answer in light and dark, at rest, with no machine, one, and one of a long name. Drawn only when
/// NOTVM_ACTION_SNAPSHOTS names a folder. The scene alone, without the palette's glass, which a picture made in the
/// process gets wrong.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]?.isEmpty == false))
func paletteQuestionPictures() throws {
    let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]!)
    try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    let keep = try Keep("palette-question-picture")
    keep.library.stillLife = true
    func draw(_ name: String) throws {
        for (scheme, mode, paper) in [(ColorScheme.light, "light", 0.95), (.dark, "dark", 0.15)] {
            let renderer = ImageRenderer(content: PaletteScene().environment(keep.library)
                .environment(\.stillFrame, true).environment(\.colorScheme, scheme)
                .frame(width: 520).background(Color(white: paper)))
            renderer.scale = 2
            let picture = NSBitmapImageRep(cgImage: try #require(renderer.cgImage))
            try #require(picture.representation(using: .png, properties: [:]))
                .write(to: out.appendingPathComponent("\(name)-\(mode).png"))
        }
    }
    try draw("egg-nobody")
    try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    try draw("egg")
    var long = Machine(name: String(repeating: "Debian for the long haul, ", count: 6), system: .linux,
                       disk: try keep.file("b.img").path)
    long.identity = Identity(model: "HP EliteBook 840")
    try keep.add(long)
    keep.library.page = .machine(long.id)
    try draw("egg-long")
}

@Test func voiceOverHearsTheWholeAnswerAndNotSoAreYouToNobody() {
    #expect(PaletteQuestion.spoken(about: nil)
        == "Shh. It can hear you. Nobody’s here yet. When they are, please don’t tell them.")
    #expect(PaletteQuestion.spoken(about: debian()).hasSuffix("doing a great job. So are you."))
}

@Test func noCountStandsBesideTheAnswerToTheQuestion() {
    #expect(!PaletteSearch.showsCount("", asked: false))
    #expect(!PaletteSearch.showsCount("are you a vm?", asked: true))
    #expect(PaletteSearch.showsCount("zzzz", asked: false))
}
