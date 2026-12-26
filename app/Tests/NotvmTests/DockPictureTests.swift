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
    let suite = "notvm.dockpicture.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }
    defaults.removePersistentDomain(forName: suite)
    #expect(DockPicture.enabled(defaults))
    defaults.set(true, forKey: DockPicture.offKey)
    #expect(!DockPicture.enabled(defaults))
    defaults.removePersistentDomain(forName: suite)
}

@Test func theDockPictureKeepsItsProportionsInsideTheIcon() {
    let bounds = NSRect(x: 0, y: 0, width: 128, height: 128)
    for size in [NSSize(width: 480, height: 270), NSSize(width: 270, height: 480), NSSize(width: 100, height: 100)] {
        let frame = DockPictureView.frame(for: size, in: bounds)
        #expect(bounds.contains(frame))
        #expect(abs(frame.width / frame.height - size.width / size.height) < 0.01)
    }
}

@Test @MainActor func theDockIconCarriesABarOfHowFarADownloadHasCome() throws {
    let view = DockPictureView(frame: NSRect(x: 0, y: 0, width: 128, height: 128))
    let bar = DockPictureView.bar(in: view.bounds)
    #expect(view.bounds.contains(bar))
    // How white the icon is at a point of the bar, given as a share of its width.
    func white(at share: Double) throws -> Double {
        let picture = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: picture)
        let scale = Double(picture.pixelsWide) / view.bounds.width
        // The bitmap counts from the top, the view from the bottom.
        let colour = try #require(picture.colorAt(x: Int((bar.minX + bar.width * share) * scale),
                                                  y: Int((view.bounds.height - bar.midY) * scale)))
        return colour.alphaComponent * colour.brightnessComponent
    }
    view.progress = 0.5
    #expect(try white(at: 0.25) > 0.8)
    #expect(try white(at: 0.75) < 0.3)
    view.progress = 1
    #expect(try white(at: 0.75) > 0.8)
}
