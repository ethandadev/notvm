import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// What the app asks of a machine for the screen commands, and which window of its own it says is in front.
@MainActor private final class Asked {
    var requests: [String] = []
}

@MainActor
private func running(_ name: String, monitors: Int, front: String = "front-monitor 1") throws -> (Keep, Machine, Asked) {
    let keep = try Keep(name)
    var new = Machine(name: name, system: .linux, disk: try keep.file("a.img").path)
    new.graphics = true
    new.monitors = monitors
    let machine = try keep.add(new)
    keep.library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
    let asked = Asked()
    keep.library.control = { _, request, _ in
        if request == "front-monitor" {
            asked.requests.append(request)
            return front
        }
        // A machine found running is also asked about its ports.
        guard request.hasPrefix("screenshot ") else { return nil }
        asked.requests.append(request)
        let path = request.split(separator: " ").last.map(String.init) ?? ""
        let picture = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 32, pixelsHigh: 20, bitsPerSample: 8,
                                       samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                       colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
        let data = picture?.representation(using: .png, properties: [:])
        return (try? data?.write(to: URL(fileURLWithPath: path))) == nil ? "cannot write it" : "ok"
    }
    return (keep, machine, asked)
}

/// The words of a `screenshot` request but its path.
private func words(_ request: String) -> String {
    request.split(separator: " ").dropLast().joined(separator: " ")
}

@Test func anAnswerThatNamesNoMonitorMeansTheFirst() {
    #expect(Library.monitor(fromFrontAnswer: "front-monitor 2") == 2)
    for other in ["unknown request", "front-monitor", "front-monitor x", "front-monitor -1", "front-monitor 4", "ok"] {
        #expect(Library.monitor(fromFrontAnswer: other) == 0)
    }
}

@Test func filesAndRequestsNameTheMonitor() {
    let day = Date(timeIntervalSince1970: 1_800_000_000)
    #expect(Library.screenshotName(of: "Debian", at: day) == "Debian 2027-01-15.png")
    #expect(Library.screenshotName(of: "Debian", display: 2, at: day) == "Debian (display 2) 2027-01-15.png")
    #expect(Library.filmName(of: "Debian", at: day) == "Debian 2027-01-15.mp4")
    #expect(Library.filmName(of: "Debian", display: 1, at: day) == "Debian (display 1) 2027-01-15.mp4")
    #expect(Library.screenshotRequest(of: 0, to: "/a b.png") == "screenshot 0 /a b.png")
    #expect(Library.screenshotRequest(of: 2, to: "/a b.png") == "screenshot monitor=2 0 /a b.png")
    #expect(Library.recordRequest(to: "/a.mp4", sound: true, monitor: 1) == "record monitor=1 sound 0 /a.mp4")
    #expect(Library.recordRequest(to: "/a.mp4", sound: false, monitor: 3) == "record monitor=3 0 /a.mp4")
}

@MainActor @Test func aMachineWithOneMonitorIsNotAskedWhichIsInFront() async throws {
    let (keep, machine, asked) = try running("one", monitors: 1)
    let clipboard = NSPasteboard.withUniqueName()
    defer { clipboard.releaseGlobally() }
    await keep.library.putScreenshot(of: machine.id, front: true, on: clipboard)
    #expect(asked.requests.map(words) == ["screenshot 0"])
    #expect(Library.displayNumber(of: 0, on: machine) == nil)
}

@MainActor @Test func theMonitorInFrontIsCopiedAndSavedAndTheFirstFromElsewhere() async throws {
    let (keep, machine, asked) = try running("two", monitors: 2)
    let clipboard = NSPasteboard.withUniqueName()
    defer { clipboard.releaseGlobally() }

    await keep.library.putScreenshot(of: machine.id, front: true, on: clipboard)
    #expect(asked.requests.first == "front-monitor")
    #expect(words(try #require(asked.requests.last)) == "screenshot monitor=1 0")
    let notice = try #require(Notices.shared.items.last { $0.text == "Screenshot of display 2 copied" })
    #expect(notice.file?.lastPathComponent == Library.screenshotName(of: machine.name, display: 2))
    Notices.shared.dismiss(notice.id)

    // From the menu bar and the like.
    asked.requests = []
    await keep.library.putScreenshot(of: machine.id, on: clipboard)
    #expect(asked.requests.map(words) == ["screenshot 0"])
    let first = try #require(Notices.shared.items.last { $0.text == "Screenshot of display 1 copied" })
    #expect(first.file?.lastPathComponent == Library.screenshotName(of: machine.name, display: 1))
    Notices.shared.dismiss(first.id)

    asked.requests = []
    let url = keep.folder.appendingPathComponent("screen.png")
    await keep.library.saveScreenshot(of: machine.id, monitor: 1, to: url)
    #expect(asked.requests.map(words) == ["screenshot monitor=1 0"])
    #expect(FileManager.default.fileExists(atPath: url.path))
}

@MainActor @Test func textIsReadFromTheMonitorInFront() async throws {
    let (keep, machine, asked) = try running("text", monitors: 3, front: "front-monitor 2")
    let clipboard = NSPasteboard.withUniqueName()
    defer { clipboard.releaseGlobally() }
    await keep.library.putScreenText(of: machine.id, front: true, on: clipboard)
    #expect(asked.requests.map { $0 == "front-monitor" ? $0 : words($0) } == ["front-monitor", "screenshot monitor=2 0"])
}

@MainActor @Test func aFilmRemembersItsMonitor() throws {
    let store = MemoryDefaults()
    let (second, first) = (UUID(), UUID())
    let recordings = Recordings(store: store)
    recordings.begin(second, file: URL(fileURLWithPath: "/tmp/b.mp4"), pid: 100, monitor: 1)
    recordings.begin(first, file: URL(fileURLWithPath: "/tmp/a.mp4"), pid: 101)
    let later = Recordings(store: store)
    later.match([second: try #require(Control.Status("running 100 /tmp/disk.img")),
                 first: try #require(Control.Status("running 101 /tmp/disk.img"))])
    #expect(later.active[second]?.display == 2)
    #expect(later.active[first]?.display == 1)
    #expect(later.active[first]?.monitor == nil)
}

/// One film at a time: while it is made, filming is shown dimmed beside the way to stop it.
@MainActor @Test func whileOneMonitorIsFilmedTheOthersCannotBe() throws {
    let (keep, machine, _) = try running("film", monitors: 2)
    keep.library.stillLife = true
    Recordings.shared.begin(machine.id, file: URL(fileURLWithPath: "/tmp/b.mp4"), monitor: 1)
    defer { Recordings.shared.end(machine.id) }
    let menu = NSHostingMenu(rootView: MachineToolsItems(library: keep.library, machine: machine))
    menu.update()
    #expect(menu.items.contains { $0.title == "Stop Recording Display 2" })
    let records = menu.items.filter { $0.title.hasPrefix("Record the Screen") }
    #expect(records.count == 2)
    #expect(records.allSatisfy { !$0.isEnabled })
}
