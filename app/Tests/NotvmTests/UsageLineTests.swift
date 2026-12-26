import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// A running card's figures, in the narrowest cards a window leaves.
@MainActor
@Test(arguments: [200.0, 255.0, 420.0])
func theUsageLineStaysOnOneLine(width: Double) throws {
    let keep = try Keep("usage-line")
    let machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    try keep.add(machine)
    keep.library.stillLife = true
    keep.library.pose(machine.id, .init(
        running: true, usage: [Usage(cores: 0.84, memory: 4_640_000_000)],
        since: Date.now.addingTimeInterval(-5000)))
    let view = UsageLine(machine: machine, sparkline: true).environment(keep.library).frame(width: width)
    let height = NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: width, height: 400)).height
    #expect(height > 0 && height < 24)
}

/// One digit more must not make the line wider, or the time would come and go on a card as its machine works.
@MainActor
@Test func theUsageLineIsAsWideWhateverItsFigures() throws {
    let keep = try Keep("usage-width")
    let machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    try keep.add(machine)
    keep.library.stillLife = true
    let since = Date.now.addingTimeInterval(-5000)
    let widths = [(0.54, 4_300_000_000), (0.6, 4_320_000_000), (6.0, 4_320_000_000)].map { cores, memory in
        keep.library.pose(machine.id, .init(
            running: true, usage: [Usage(cores: cores, memory: UInt64(memory))], since: since))
        let view = UsageLine(machine: machine, sparkline: true).environment(keep.library).fixedSize()
        return NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: 2000, height: 400)).width
    }
    #expect(Set(widths).count == 1, "\(widths)")
}
