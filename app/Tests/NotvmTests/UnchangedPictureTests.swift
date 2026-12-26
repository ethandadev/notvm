import AppKit
import Observation
import Testing

@testable import Notvm

/// A picture's file, of one shade.
private func file(_ shade: UInt8) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 4, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0,
                               bitsPerPixel: 0)!
    for at in 0..<(rep.bytesPerRow * 4) { rep.bitmapData![at] = at % 4 == 3 ? 255 : shade }
    return rep.representation(using: .png, properties: [:])!
}

@MainActor
@Test func aScreenOnWhichNothingMovedIsNotDrawnAgain() throws {
    let machine = Machine(name: "Still", system: .linux, disk: "/nowhere/still.img")
    let library = try Keep("still", machines: [machine]).library
    library.showPicture(file(40), of: machine.id)
    let first = try #require(library.pictures[machine.id])

    nonisolated(unsafe) var told = 0
    withObservationTracking { _ = library.pictures } onChange: { told += 1 }
    library.showPicture(file(40), of: machine.id)
    #expect(told == 0)
    #expect(library.pictures[machine.id] === first)

    library.showPicture(file(200), of: machine.id)
    #expect(told == 1)
    #expect(library.pictures[machine.id] !== first)

    // One put there from elsewhere is replaced, though the file is the one last read.
    library.keepPicture(NSImage(), of: machine.id)
    library.showPicture(file(200), of: machine.id)
    #expect(library.pictures[machine.id]?.size.width == 4)
}

@MainActor
@Test func theDockIconIsNotDrawnAgainForAScreenOnWhichNothingMoved() {
    let dock = DockPicture()
    let (one, other) = (UUID(), UUID())
    #expect(dock.take(file(40), of: one))
    #expect(!dock.take(file(40), of: one))
    #expect(dock.take(file(200), of: one))
    // Another machine's screen may look the same, as when both are at the same prompt.
    #expect(dock.take(file(200), of: other))
    #expect(!dock.take(Data("no picture".utf8), of: other))
}
