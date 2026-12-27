import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures, in light and dark, of what is said of a running machine. Drawn only when NOTVM_WATCH_SNAPSHOTS names a
/// folder to put them in. Drawn in the process, so glass and blur may be missing:
///
///     NOTVM_WATCH_SNAPSHOTS=/tmp/watch swift test --filter watchPictures
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_WATCH_SNAPSHOTS"]?.isEmpty == false))
func watchPictures() async throws {
    let pictures = try Pictures(ProcessInfo.processInfo.environment["NOTVM_WATCH_SNAPSHOTS"]!)
    let keep = try Keep("watch")
    let library = keep.library
    library.stillLife = true
    let machine = try keep.add(Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path))
    library.pose(machine.id, .init(running: true, pid: 99_999))
    library.poseVolume(machine.id, 60)
    try await pictures.draw("volume", 600, 90) {
        Form { VolumeSection(machine: machine.id) }.formStyle(.grouped).environment(library)
    }

    var used = try keep.add(Machine(name: "Arch", system: .linux, disk: try keep.file("b.img").path))
    used.use = MachineUse(total: 51_840, run: 0)
    library.update(used)
    try await pictures.draw("used", 600, 90) {
        Form { UsedTimeSection(machine: used) }.formStyle(.grouped).environment(library)
    }
    library.pose(machine.id, .init(running: true, pid: 99_999, since: .now.addingTimeInterval(-8040)))
    try await pictures.draw("header", 700, 232) { MachineHeader(machine: machine).environment(library) }

    // Made-up room: paused for want of it, then warned of it.
    for (name, free, paused) in [("room-paused", Int64(2_100_000_000), true), ("room-low", 9_400_000_000, false)] {
        library.pose(machine.id, .init(running: true, paused: paused, pid: 99_999))
        var watch = RoomWatch()
        _ = watch.look(free: free, limits: RoomLimits(total: 994_000_000_000), paused: false, canPause: true)
        _ = watch.look(free: free, limits: RoomLimits(total: 994_000_000_000), paused: paused, canPause: true)
        library.room.watches[machine.id] = watch
        library.room.readings[machine.id] = .init(free: free, total: 994_000_000_000, volume: "Macintosh HD")
        try await pictures.draw(name, 700, 80) { RoomBanner(machine: machine).environment(library) }
    }
}
