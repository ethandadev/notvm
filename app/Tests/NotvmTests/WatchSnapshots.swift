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
}
