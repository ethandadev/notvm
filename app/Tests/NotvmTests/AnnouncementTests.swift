import Foundation
import Testing

@testable import Notvm

private func standing(_ state: MachineState, activity: String? = nil, suspending: Bool = false,
                      restarting: Bool = false) -> Announcements.Standing {
    .init(name: "Debian", state: state, activity: activity, suspending: suspending, restarting: restarting)
}

@Test func nothingIsSaidOfTheFirstLookOrOfAMachineJustListed() {
    #expect(Announcements.sentences(from: [:], to: [UUID(): standing(.running)]) == [])
}

@Test func eachChangeOfAMachineIsOneSentence() {
    let id = UUID()
    func said(_ before: Announcements.Standing, _ after: Announcements.Standing, roundSaid: Bool = false) -> [String] {
        Announcements.sentences(from: [id: before], to: [id: after], roundSaid: roundSaid)
    }
    #expect(said(standing(.off), standing(.running)) == ["Debian: Running"])
    #expect(said(standing(.running), standing(.paused)) == ["Debian: Paused"])
    #expect(said(standing(.running, suspending: true), standing(.suspended)) == ["Debian: Suspended"])
    #expect(said(standing(.running), standing(.running, suspending: true)) == ["Debian: Suspending…"])
    #expect(said(standing(.running), standing(.running, suspending: true), roundSaid: true) == [])
    #expect(said(standing(.off), standing(.off, activity: "Exporting…")) == ["Debian: Exporting…"])
    // Its end is for its notice to say.
    #expect(said(standing(.off, activity: "Exporting…"), standing(.off)) == [])
    #expect(said(standing(.running), standing(.running)) == [])
}

@Test func aRestartSpeaksForItself() {
    let id = UUID()
    let steps = [standing(.running), standing(.running, restarting: true), standing(.off, restarting: true),
                 standing(.off, activity: "Taking a snapshot…", restarting: true), standing(.running)]
    for (before, after) in zip(steps, steps.dropFirst()) {
        #expect(Announcements.sentences(from: [id: before], to: [id: after]) == [])
    }
}

@Test func sentencesSaidTogetherHaveOneStopEach() {
    #expect(Announcements.joined(["Debian: Running", "Finished installing?", "It is off."])
        == "Debian: Running. Finished installing? It is off.")
}

@Test func onlyWhatIsNewAtTheFootIsSaid() {
    #expect(Announcements.added(["a", "a", "b"], to: ["a"]) == ["a", "b"])
    #expect(Announcements.added([], to: ["a"]) == [])
}

@MainActor @Test func aBannerIsSpokenOnceForEachMachine() {
    let (one, two) = (UUID(), UUID())
    #expect(Announcements.firstTime("waiting", of: one))
    #expect(!Announcements.firstTime("waiting", of: one))
    #expect(Announcements.firstTime("waiting", of: two) && Announcements.firstTime("failure", of: one))
}

@MainActor @Test func aDismissedFailureIsNewsWhenItComesBack() {
    let machine = UUID()
    #expect(Announcements.firstTime("failure", of: machine))
    #expect(!Announcements.firstTime("failure", of: machine))
    Announcements.forget("failure", of: machine)
    #expect(Announcements.firstTime("failure", of: machine))
}
