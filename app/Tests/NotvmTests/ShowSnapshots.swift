import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// Pictures, in light and dark, of what is there to be shown off. Drawn only when NOTVM_SHOW_SNAPSHOTS names a folder to
/// put them in. Drawn in the process, so glass, blur and some system controls may be missing or plain:
///
///     NOTVM_SHOW_SNAPSHOTS=/tmp/show swift test --filter showPictures
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_SHOW_SNAPSHOTS"]?.isEmpty == false))
func showPictures() async throws {
    let pictures = try Pictures(ProcessInfo.processInfo.environment["NOTVM_SHOW_SNAPSHOTS"]!)
    let keep = try Keep("show")
    keep.library.stillLife = true
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img").path)
    (machine.accent, machine.glyph) = ("teal", "flask")
    try keep.add(machine)
    let plain = try keep.add(Machine(name: "Windows 11", system: .windows, disk: try keep.file("b.img").path))

    try await pictures.draw("sidebar", 240, 130) {
        List {
            MachineRow(machine: machine, state: .running)
            MachineRow(machine: plain, state: .off)
        }
        .listStyle(.sidebar)
        .environment(keep.library)
    }

    var facts = Health.Facts()
    (facts.macFree, facts.diskUsed, facts.diskSize) = (6 << 30, 60 << 30, 64 << 30)
    facts.newestSnapshot = Date.now.addingTimeInterval(-45 * 86_400)
    try await pictures.draw("banners", 700, 150) { HealthStrip(machine: machine, posed: facts).environment(keep.library) }
    keep.library.pose(machine.id, .init(running: true))
    try await pictures.draw("banners-running", 700, 150) {
        HealthStrip(machine: machine, posed: facts).environment(keep.library)
    }
    keep.library.restarts[machine.id] = Restart(snapshot: false, deadline: .now + .seconds(Restart.patience))
    try await pictures.draw("header-restarting", 700, 232) { MachineHeader(machine: machine).environment(keep.library) }
    keep.library.restarts = [:]
    try JSONEncoder().encode(machine)
        .write(to: keep.library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json"))
    var changed = machine
    changed.cpus += 1
    try await pictures.draw("changes-waiting", 700, 60) {
        HealthStrip(machine: changed, posed: Health.Facts()).environment(keep.library)
    }
    keep.library.pose(machine.id, .init(running: true, snapshots: ["before-upgrade"]))
    try await pictures.draw("snapshots-running", 600, 290) {
        Form { SnapshotsView(machine: machine) }.formStyle(.grouped).environment(keep.library)
    }
    var ported = machine
    ported.advanced.forward = "2222:22, 8080:80"
    ported.sshUser = "ada lovelace"
    try await pictures.draw("ports-running", 600, 290) {
        Form {
            Section("Storage and access") {
                PortsRow(machine: .constant(ported), running: true,
                         posed: [.init(host: 2222, guest: 22), .init(host: 8080, guest: 80), .init(host: 4000, guest: 443)])
            }
        }
        .formStyle(.grouped).environment(keep.library)
    }
    try await pictures.draw("add-port", 300, 190) {
        AddPortForm(forward: "2222:22", live: nil, add: { _ in }, host: "2222", guest: "80")
            .environment(\.stillFrame, true)
    }
    let screen = NSImage(size: NSSize(width: 640, height: 400), flipped: false) { rect in
        NSGradient(starting: .systemIndigo, ending: .systemTeal)?.draw(in: rect, angle: 30)
        return true
    }
    let order = keep.library.machines.map(\.id)
    keep.library.pose(machine.id, .init(running: true))
    try await pictures.draw("look-running", 800, 560) {
        LargePreview(preview: Preview(machine: machine.id, order: order), posed: (screen, nil))
            .environment(keep.library)
            .environment(\.stillFrame, true)
    }
    keep.library.apply([:])
    keep.library.apply([:])
    try await pictures.draw("look-off", 800, 560) {
        LargePreview(preview: Preview(machine: machine.id, order: order),
                     posed: (screen, Date(timeIntervalSince1970: 1_790_000_000)))
            .environment(keep.library)
            .environment(\.stillFrame, true)
    }
    keep.library.pose(machine.id, .init(running: true))
    keep.library.showFloating = { _ in }
    keep.library.float(machine.id)
    try await pictures.draw("floating", 320, 230) { FloatingView(posed: screen).environment(keep.library) }
    try await pictures.draw("floating-hover", 320, 230) {
        FloatingView(posed: screen, posedHover: true).environment(keep.library)
    }
}

/// Draws views in a window that is never shown, and writes each as a picture in both appearances.
@MainActor
struct Pictures {
    let out: URL

    init(_ folder: String) throws {
        out = URL(fileURLWithPath: folder)
        try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
    }

    func draw(_ name: String, _ width: CGFloat, _ height: CGFloat, @ViewBuilder _ view: () -> some View) async throws {
        for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
            NSApplication.shared.appearance = NSAppearance(named: appearance)
            let host = NSHostingView(rootView: view()
                .frame(width: width, height: height, alignment: .top)
                .background(Color(nsColor: .windowBackgroundColor)))
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                                  styleMask: .borderless, backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: appearance)
            window.contentView = host
            try await Task.sleep(for: .milliseconds(600))
            host.layoutSubtreeIfNeeded()
            let picture = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: picture)
            // On the window's color: what is a material is not drawn here.
            let backed = NSImage(size: host.bounds.size, flipped: false) { bounds in
                host.effectiveAppearance.performAsCurrentDrawingAppearance {
                    NSColor.windowBackgroundColor.setFill()
                    bounds.fill()
                }
                return picture.draw(in: bounds, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true,
                                    hints: nil)
            }
            let flat = try #require(backed.tiffRepresentation.flatMap(NSBitmapImageRep.init(data:)))
            try #require(flat.representation(using: .png, properties: [:]))
                .write(to: out.appendingPathComponent("\(name)-\(mode).png"))
        }
        NSApplication.shared.appearance = nil
    }
}
