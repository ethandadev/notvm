import Foundation
import Testing

@testable import Notvm

private let list = [
    Machine(name: "Windows 11", system: .windows, disk: "w.img"),
    Machine(name: "Arch Linux", system: .linux, disk: "a.img"),
    Machine(name: "Café Debian", system: .linux, disk: "d.img"),
    Machine(name: "macOS Tahoe", system: .macos, disk: "m.img"),
]

@Test func aTypedNameFindsMachinesExactlyThenByStartThenByContent() {
    #expect(MachineIntentRules.matching("arch linux", in: list).map(\.name) == ["Arch Linux"])
    #expect(MachineIntentRules.matching("cafe", in: list).map(\.name) == ["Café Debian"])
    #expect(MachineIntentRules.matching("tahoe", in: list).map(\.name) == ["macOS Tahoe"])
    #expect(MachineIntentRules.matching("zzz", in: list).isEmpty)
    #expect(MachineIntentRules.matching("  ", in: list).count == 4)
}

@Test func theIntentsRefuseWhatTheStateDoesNotAllow() {
    let linux = list[1], mac = list[3]
    typealias Rules = MachineIntentRules
    #expect(Rules.refusal(.start, machine: linux, state: .off, busy: false) == nil)
    #expect(Rules.refusal(.start, machine: linux, state: .running, busy: false) == .alreadyRunning)
    #expect(Rules.refusal(.start, machine: linux, state: .off, busy: true) == .busy)
    #expect(Rules.refusal(.resume, machine: linux, state: .suspended, busy: false) == nil)
    #expect(Rules.refusal(.resume, machine: linux, state: .off, busy: false) == .notSuspended)
    #expect(Rules.refusal(.shutDown, machine: linux, state: .off, busy: false) == .notRunning)
    #expect(Rules.refusal(.shutDown, machine: linux, state: .paused, busy: false) == nil)
    #expect(Rules.refusal(.suspend, machine: linux, state: .running, busy: false) == nil)
    #expect(Rules.refusal(.suspend, machine: mac, state: .running, busy: false) == .cannotSuspend)
    #expect(Rules.refusal(.suspend, machine: linux, state: .off, busy: false) == .notRunning)
    #expect(Rules.refusal(.snapshot, machine: linux, state: .off, busy: false) == nil)
    #expect(Rules.refusal(.snapshot, machine: linux, state: .running, busy: false) == .mustBeOff)
    var template = linux
    template.template = true
    #expect(Rules.refusal(.start, machine: template, state: .template, busy: false) == .isTemplate)
}

@Test func theIntentsSayWhyInPlainWords() {
    let all: [NotvmIntentError] = [.appNotOpen, .noMachine("X"), .refused(.mustBeOff, name: "X"), .refused(.busy, name: "X")]
    for error in all {
        let words = String(localized: error.localizedStringResource)
        #expect(!words.isEmpty && !words.contains("!"))
    }
}
