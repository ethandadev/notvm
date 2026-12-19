import AppKit
import Foundation
import Testing

@testable import Notvm

@Test func theDockShowsTheOnlyRunningMachineOrTheSelectedOne() {
    let (a, b, c) = (UUID(), UUID(), UUID())
    #expect(DockPicture.choose(running: [], selected: a) == nil)
    #expect(DockPicture.choose(running: [a], selected: nil) == a)
    #expect(DockPicture.choose(running: [a], selected: b) == a)
    #expect(DockPicture.choose(running: [a, b], selected: nil) == nil)
    #expect(DockPicture.choose(running: [a, b], selected: b) == b)
    #expect(DockPicture.choose(running: [a, b], selected: c) == nil)
}

@Test func theDockPictureIsLookedAtEveryFewSecondsAndCanBeTurnedOff() throws {
    let start = Date(timeIntervalSince1970: 1000)
    #expect(DockPicture.due(last: .distantPast, now: start))
    #expect(!DockPicture.due(last: start, now: start.addingTimeInterval(1)))
    #expect(DockPicture.due(last: start, now: start.addingTimeInterval(DockPicture.interval)))
    let defaults = try #require(UserDefaults(suiteName: "notvm.dockpicture.tests"))
    defaults.removePersistentDomain(forName: "notvm.dockpicture.tests")
    #expect(DockPicture.enabled(defaults))
    defaults.set(true, forKey: DockPicture.offKey)
    #expect(!DockPicture.enabled(defaults))
    defaults.removePersistentDomain(forName: "notvm.dockpicture.tests")
}

@Test func theDockPictureKeepsItsProportionsInsideTheIcon() {
    let bounds = NSRect(x: 0, y: 0, width: 128, height: 128)
    for size in [NSSize(width: 480, height: 270), NSSize(width: 270, height: 480), NSSize(width: 100, height: 100)] {
        let frame = DockPictureView.frame(for: size, in: bounds)
        #expect(bounds.contains(frame))
        #expect(abs(frame.width / frame.height - size.width / size.height) < 0.01)
    }
}
