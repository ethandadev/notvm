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
