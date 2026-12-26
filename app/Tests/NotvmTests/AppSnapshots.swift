import AppKit
import ScreenCaptureKit
import SwiftUI
import Testing
import UniformTypeIdentifiers

@testable import Notvm

/// Pictures of every screen of the app outside the welcome, in light and dark mode, with made-up machines in a library
/// of their own. They are drawn only when NOTVM_SNAPSHOTS names a folder to put them in, and NOTVM_SNAPSHOTS_ONLY can
/// name the starts of the pictures wanted, separated by commas:
///
///     NOTVM_SNAPSHOTS=/tmp/app swift test --filter AppSnapshots
///
/// Each screen is shown in a real window that sits beneath the desktop picture, where nobody sees it, and taken from the
/// window server as the Mac shows it: glass, sheets, alerts and the window's own toolbar included, which drawing the
/// views in the process leaves out. That needs the permission to record the screen. Nothing of the user's is read, no
/// machine is asked anything and no tool is run.
@MainActor
@Suite(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_SNAPSHOTS"]?.isEmpty == false), .serialized)
struct AppSnapshots {
    /// What one picture shows.
    enum Scene {
        /// The main window, as the app opens it.
        case main(width: CGFloat = 940, height: CGFloat = 660)
        /// The main window, tall enough for the whole of a machine's page to show.
        static let tall = Scene.main(height: 1520)
        /// The popover of the toolbar's Mac Connections button, alone.
        case connections
        /// The same, asking for a network's password.
        case wifiPassword(String)
        /// The settings window, on one of its tabs.
        case settings(SettingsView.Pane)
        /// The Storage window.
        case storage(width: CGFloat = 620, height: CGFloat = 640)
        /// The window that sends a machine to another Mac and takes one.
        case transfer(@MainActor (World, TransferWindow) -> Void)
        /// The window that sets a machine up for x86-64 programs.
        case x86(String, width: CGFloat = 620, height: CGFloat = 640, @MainActor (X86Setup) -> Void)
        /// A menu's items, drawn: the system's own menus cannot be put in a window.
        case menu(MenuSource)
        /// An alert the app puts up on its own, as quitting does.
        case alert(@MainActor () -> NSAlert)
    }

    enum MenuSource {
        case menuBar(open: String?)
        /// What the app adds to the View menu.
        case view
        /// The Machine menu of the menu bar, for the selected machine.
        case machine
        case sidebar(String)
        /// The More menu of a machine's toolbar.
        case tools(String, open: String? = nil)
    }

    struct Shot {
        let name: String
        var scene = Scene.main()
        /// Sets up the world for it: the page, what the machines are doing, what is asked.
        var setUp: @MainActor (World) -> Void = { _ in }
        /// Done in the window once it is up, for what no state of the app can ask for.
        var then: (@MainActor (NSWindow) -> Void)?
    }

    // MARK: - The world the pictures are of

    /// A library of made-up machines, and the Mac's Wi-Fi and Bluetooth as they are made up to be.
    @MainActor
    final class World {
        let library: Library
        let wifi = WiFi()
        let bluetooth = Bluetooth()
        let connections = Connections()
        let store: UserDefaults
        private var named: [String: Machine] = [:]

        init(folder: URL, machines: [Machine], store: UserDefaults) throws {
            self.store = store
            try JSONEncoder().encode(machines).write(to: folder.appendingPathComponent("machines.json"))
            setenv("NOTVM_LIBRARY", folder.path, 1)
            // Where the app looks for notvm, its firmware and the disks of a first run: nothing is there.
            setenv("NOTVM_ROOT", folder.path, 1)
            library = Library()
            library.stillLife = true
            library.downloads.stillLife = true
            wifi.pose(on: true, current: "Harbour", networks: Samples.networks, namesAllowed: true)
            bluetooth.pose(on: true, devices: Samples.devices)
            for machine in library.machines { named[machine.name] = machine }
        }

        subscript(name: String) -> Machine { named[name]! }

        func show(_ name: String, tab: MachineTab = .general) {
            store.set(tab.rawValue, forKey: "machineTab")
            library.page = .machine(self[name].id)
        }

        /// So many snapshots of a machine that is off, or the one `running` poses, with what `notvm snapshot` keeps of
        /// each: when it was taken, what it was taken from, and a note on some. The second has no picture.
        func snapshots(_ count: Int, of name: String, as layout: SnapshotsView.Layout = .list,
                       running: Library.Pose? = nil) {
            let machine = self[name]
            let folder = URL(fileURLWithPath: machine.disk + ".snapshots")
            try? FileManager.default.createDirectory(at: folder.appendingPathComponent(".state"),
                                                     withIntermediateDirectories: true)
            let words = ["fresh-install", "updates-done", "before-postgres-17", "postgres-17", "try-wayland", "before-restore"]
            let names = (0..<count).map { $0 < words.count ? words[$0] : "2026-11-\(String(format: "%02d", $0 % 28 + 1))-\(SnapshotOrder.words[$0 % 10])-\($0)" }
            func keep(_ text: String, _ file: String) {
                try? Data(text.utf8).write(to: folder.appendingPathComponent(file))
            }
            for (index, snapshot) in names.enumerated() {
                keep("", snapshot)
                let made = Date.now.addingTimeInterval(-Double(count - index) * 86_400 * 1.4)
                try? FileManager.default.setAttributes(
                    [.creationDate: made, .modificationDate: made], ofItemAtPath: folder.appendingPathComponent(snapshot).path)
                // Mostly a line, with a branch now and then.
                if index > 0 { keep(names[index % 4 == 0 ? index / 2 : index - 1], ".state/\(snapshot).parent") }
            }
            if count > 2 { keep("Everything set up, before the move to version 17 of the database", ".state/\(names[2]).note") }
            keep(names[count - 1], ".current")
            store.set(layout.rawValue, forKey: Settings.snapshotLayout)
            show(name, tab: .snapshots)
            var pose = running ?? .init(picture: Samples.screen(machine.system))
            pose.snapshots = names
            let picture = Samples.screen(machine.system)
            for (index, snapshot) in names.enumerated() {
                pose.snapshotSizes[snapshot] = Int64(index + 3) << 29
                if index != 1 { pose.snapshotPictures[snapshot] = picture }
            }
            self.pose(name, pose)
        }

        /// As the app keeps of a machine that went to another Mac.
        func sent(_ name: String, to mac: String, started: Bool = false) {
            var marks = TransferMarks()
            marks.sent[self[name].id.uuidString] = .init(to: mac, at: .now, started: started)
            try? JSONEncoder().encode(marks).write(to: library.folder.appendingPathComponent("transfers.json"))
        }

        func pose(_ name: String, _ pose: Library.Pose) { library.pose(self[name].id, pose) }

        /// As the app tells of a machine that stopped with an error, crash report and all. The alert that says so is
        /// left out when `alert` is false: a sheet in a window taller than the display is not taken whole.
        func crash(_ name: String, alert: Bool = true) {
            let machine = self[name]
            library.pose(machine.id, .init(picture: Samples.screen(machine.system), console: Samples.crashConsole,
                                           snapshots: Samples.snapshots))
            if alert {
                let words = Library.stopped(machine.name, why: nil, report: true, thrownAway: false)
                library.alert(words.title, words.message)
            }
            library.crashReport = Library.crashReports.appendingPathComponent(Samples.crashReport)
        }
    }

    // MARK: - The pictures

    static var shots: [Shot] {
        // Machines running, paused, off, suspended and kept as a template, as All Machines shows them.
        let mixed: @MainActor (World) -> Void = { world in
            world.library.page = .overview
            world.pose("Ubuntu 24.04", Samples.running(.linux))
            world.pose("Windows 11", Samples.running(.windows, paused: true))
            world.pose("macOS Tahoe", .init(picture: Samples.screen(.macos)))
        }
        var shots: [Shot] = [
            Shot(name: "01-library-empty") { world in
                world.library.page = nil
                for machine in world.library.machines { world.library.remove(machine.id) }
            },
            Shot(name: "02-all-machines", setUp: mixed),
            Shot(name: "03-all-machines-empty") { world in
                for machine in world.library.machines { world.library.remove(machine.id) }
                world.library.page = .overview
            },
            Shot(name: "04-all-machines-every-card", scene: .main(height: 1180), setUp: mixed),
        ]
        // The machine's page: each tab, stopped, running, suspended, and stopped with an error.
        for (place, tab) in MachineTab.allCases.enumerated() {
            let prefix = "\(10 + place)-machine-\(tab.rawValue.lowercased())"
            shots += [
                Shot(name: "\(prefix)-a-stopped", scene: .tall) { world in
                    world.show("Ubuntu 24.04", tab: tab)
                    world.pose("Ubuntu 24.04", .init(picture: Samples.screen(.linux), console: Samples.bootConsole,
                                                     snapshots: Samples.snapshots))
                },
                Shot(name: "\(prefix)-b-running", scene: .tall) { world in
                    world.show("Ubuntu 24.04", tab: tab)
                    var pose = Samples.running(.linux)
                    pose.snapshots = Samples.snapshots
                    world.pose("Ubuntu 24.04", pose)
                },
                Shot(name: "\(prefix)-c-suspended", scene: .tall) { world in
                    world.show("Debian (testing)", tab: tab)
                    world.pose("Debian (testing)", .init(picture: Samples.screen(.linux), console: Samples.debianConsole,
                                                         snapshots: ["before-upgrade"]))
                },
                Shot(name: "\(prefix)-d-crashed", scene: .tall) { world in
                    world.show("Ubuntu 24.04", tab: tab)
                    world.crash("Ubuntu 24.04", alert: false)
                },
            ]
        }
        shots += [
            Shot(name: "19-machine-crashed-alert") { world in
                world.show("Ubuntu 24.04")
                world.crash("Ubuntu 24.04")
            },
            Shot(name: "20-machine-paused") { world in
                world.show("Windows 11")
                world.pose("Windows 11", Samples.running(.windows, paused: true))
            },
            Shot(name: "21-machine-suspending") { world in
                world.show("Ubuntu 24.04")
                var pose = Samples.running(.linux)
                pose.suspending = true
                world.pose("Ubuntu 24.04", pose)
            },
            Shot(name: "22-machine-copying-disk") { world in
                world.show("Ubuntu 24.04")
                world.pose("Ubuntu 24.04", .init(picture: Samples.screen(.linux), activity: "Duplicating…"))
            },
            Shot(name: "23-machine-template", scene: .tall) { world in world.show("Fedora template") },
            Shot(name: "24-machine-throwaway", scene: .tall) { world in
                world.show("Trying alpine-standard-3.21.2-aarch64")
                world.pose("Trying alpine-standard-3.21.2-aarch64", Samples.running(.custom))
            },
            Shot(name: "25-machine-windows-hardware", scene: .tall) { world in world.show("Windows 11", tab: .hardware) },
            Shot(name: "26-machine-windows-display", scene: .tall) { world in world.show("Windows 11", tab: .display) },
            Shot(name: "27-machine-macos-running") { world in
                world.show("macOS Tahoe")
                world.pose("macOS Tahoe", Samples.running(.macos))
            },
            Shot(name: "28-machine-macos-hardware", scene: .tall) { world in world.show("macOS Tahoe", tab: .hardware) },
            Shot(name: "29-machine-narrow-window", scene: .main(width: 780, height: 600)) { world in
                world.show("Ubuntu 24.04")
                world.pose("Ubuntu 24.04", Samples.running(.linux))
            },
            // The hardware of a machine that is off takes one line or two, by the room there is.
            Shot(name: "29-machine-narrow-window-stopped", scene: .main(width: 780, height: 600)) { world in
                world.show("Ubuntu 24.04")
                world.pose("Ubuntu 24.04", .init(picture: Samples.screen(.linux)))
            },
            Shot(name: "29-machine-wide-window-stopped", scene: .main(width: 1180)) { world in
                world.show("Ubuntu 24.04")
                world.pose("Ubuntu 24.04", .init(picture: Samples.screen(.linux)))
            },
            Shot(name: "30-machine-disk-elsewhere", scene: .tall) { world in world.show("Kali (external disk)") },
            // A machine that has never run: nothing printed, nothing saved.
            Shot(name: "31-machine-console-empty", scene: .tall) { world in world.show("Windows 11", tab: .console) },
            Shot(name: "32-machine-snapshots-empty") { world in
                world.show("Windows 11", tab: .snapshots)
                world.pose("Windows 11", .init(snapshots: []))
            },
            Shot(name: "33-machine-custom-hardware", scene: .tall) { world in
                world.show("Trying alpine-standard-3.21.2-aarch64", tab: .hardware)
            },
            Shot(name: "34-machine-every-name", scene: .tall) { world in
                world.show("Ubuntu 24.04", tab: .hardware)
                world.library.asked = .names
            },

            Shot(name: "40-installers") { $0.library.page = .installers },
            Shot(name: "41-installers-under-way") { world in
                world.library.page = .installers
                let downloads = world.library.downloads
                downloads.pose(Installer.all[0], .offered(Samples.offer("debian-13.2.0-arm64-netinst.iso", 742)))
                downloads.pose(Installer.all[1], .fetching(DownloadProgress(done: 1_700_000_000, total: 4_000_000_000, secondsLeft: 360)))
                downloads.pose(Installer.all[2], .checking)
                downloads.pose(Installer.all[3], .failed(Downloads.Failure.corrupt.localizedDescription))
                downloads.pose(Installer.macos, .finding)
            },
            Shot(name: "42-installers-already-downloaded") { world in
                world.library.page = .installers
                world.library.downloads.pose(
                    Installer.all[0], .offered(Samples.offer("debian-13.2.0-arm64-netinst.iso", 742, kept: true)))
                world.library.downloads.pose(Installer.macos, .failed(Downloads.Failure.noMac("").localizedDescription))
            },

            Shot(name: "43-opening-a-machine") { world in
                world.library.page = .overview
                world.library.pose(working: ["Opening Work laptop.notvm…"])
            },

            Shot(name: "50-connections", scene: .connections),
            Shot(name: "51-connections-no-location", scene: .connections) { world in
                world.wifi.pose(on: true, current: nil, networks: [], namesAllowed: false, canAsk: true)
            },
            Shot(name: "52-connections-off", scene: .connections) { world in
                world.wifi.pose(on: false, current: nil, networks: [], namesAllowed: true)
                world.bluetooth.pose(on: false, devices: [])
            },
            Shot(name: "53-wifi-password", scene: .wifiPassword("Lighthouse 5G")),
            Shot(name: "54-connections-problems", scene: .connections) { world in
                world.wifi.problem = WiFi.couldNotJoin("Studio 5G", secured: true)
                world.bluetooth.problem = String(localized: "“MX Master 3S” did not answer.")
            },
            Shot(name: "55-connections-in-the-window") { world in
                world.library.page = .overview
                world.connections.shown = true
            },

            Shot(name: "60-new-machine") { world in
                world.show("Ubuntu 24.04")
                world.library.creating = true
            },
            Shot(name: "61-new-machine-download") { world in
                world.library.page = .overview
                world.library.downloads.pose(
                    Installer.all[1], .offered(Samples.offer("ubuntu-24.04.3-live-server-arm64.iso", 3_160)))
                world.library.preferredInstaller = Installer.all[1].id
                world.library.creating = true
            },
            Shot(name: "62-new-machine-looking") { world in
                world.library.page = .overview
                world.library.downloads.pose(Installer.all[2], .finding)
                world.library.preferredInstaller = Installer.all[2].id
                world.library.creating = true
            },
            Shot(name: "63-new-machine-download-failed") { world in
                world.library.page = .overview
                world.library.downloads.pose(
                    Installer.all[0], .failed(Downloads.Failure.refused("cdimage.debian.org").localizedDescription))
                world.library.preferredInstaller = Installer.all[0].id
                world.library.creating = true
            },
            Shot(name: "64-new-machine-macos") { world in
                world.library.page = .overview
                world.library.preferredSystem = .macos
                world.library.downloads.pose(
                    Installer.macos, .offered(Samples.offer("UniversalMac_26.2_25C56_Restore.ipsw", 17_900)))
                world.library.preferredInstaller = Installer.macos.id
                world.library.creating = true
            },
            Shot(name: "65-new-machine-already-downloading") { world in
                world.library.page = .overview
                world.library.downloads.pose(Installer.all[3], .fetching(DownloadProgress(done: 520_000_000, total: 742_000_000)))
                world.library.preferredInstaller = Installer.all[3].id
                world.library.creating = true
            },
            Shot(name: "66-new-machine-macos-own-image") { world in
                world.library.page = .overview
                world.library.preferredSystem = .macos
                world.library.creating = true
            },

            Shot(name: "70-remove") { world in
                world.show("Ubuntu 24.04")
                world.library.removing = world["Ubuntu 24.04"]
            },
            Shot(name: "71-remove-disk-elsewhere") { world in
                world.show("Kali (external disk)")
                world.library.removing = world["Kali (external disk)"]
            },
            Shot(name: "72-force-stop") { world in
                world.show("Ubuntu 24.04")
                world.pose("Ubuntu 24.04", Samples.running(.linux))
                world.library.stopping = world["Ubuntu 24.04"].id
            },
            Shot(name: "73-try-an-iso") { world in
                world.library.page = .overview
                world.library.trying = URL(fileURLWithPath: "/Users/sample/Downloads/archlinuxarm-2026.12.01-aarch64.iso")
            },
            Shot(name: "74-try-a-disk-image") { world in
                world.library.page = .overview
                world.library.trying = URL(fileURLWithPath: "/Users/sample/Downloads/haiku-r1beta5-arm64.img")
            },
            Shot(name: "75-problem") { world in
                world.show("Windows 11")
                let disk = "~/Library/Application Support/notvm/Disks/8D41E0B7.img"
                world.library.alert("Cannot start “Windows 11”",
                                    "Its disk file is missing: \(disk). Move the file back, or remove this machine.")
            },
            Shot(name: "76-command-palette") { world in
                world.show("Ubuntu 24.04")
                world.pose("Ubuntu 24.04", Samples.running(.linux))
                world.library.showingPalette = true
            },
            Shot(name: "76-command-palette-no-match") { world in
                world.show("Ubuntu 24.04")
                world.library.asked = .palette("teleport")
                world.library.showingPalette = true
            },

            // The questions a machine's page asks.
            Shot(name: "77-discard-saved-state") { world in
                world.show("Debian (testing)")
                world.pose("Debian (testing)", .init(picture: Samples.screen(.linux), console: Samples.debianConsole))
                world.library.asked = .discardSavedState
            },
            Shot(name: "78-snapshot-restore") { world in
                world.show("Ubuntu 24.04", tab: .snapshots)
                world.pose("Ubuntu 24.04", .init(picture: Samples.screen(.linux), snapshots: Samples.snapshots))
                world.library.asked = .restore("before-postgres-17")
            },
            // The one a restore takes by itself, on a machine whose saved state the restore would lose.
            Shot(name: "78-snapshot-restore-suspended") { world in
                world.show("Debian (testing)", tab: .snapshots)
                world.pose("Debian (testing)", .init(picture: Samples.screen(.linux), snapshots: ["before-restore"]))
                world.library.asked = .restore("before-restore")
            },
            Shot(name: "79-snapshot-delete") { world in
                world.show("Ubuntu 24.04", tab: .snapshots)
                world.pose("Ubuntu 24.04", .init(picture: Samples.screen(.linux), snapshots: Samples.snapshots))
                world.library.asked = .delete("fresh-install")
            },
            Shot(name: "79-grow-disk") { world in
                world.show("Ubuntu 24.04")
                world.pose("Ubuntu 24.04", .init(picture: Samples.screen(.linux)))
                world.library.asked = .grow(gigabytes: 96)
            },

            Shot(name: "80-settings-general", scene: .settings(.general)),
            Shot(name: "80-settings-keyboard", scene: .settings(.keyboard)),
            Shot(name: "80-settings-new-machines", scene: .settings(.newMachines)),
            Shot(name: "81-menu-bar-extra", scene: .menu(.menuBar(open: "Ubuntu 24.04"))) { world in
                world.pose("Ubuntu 24.04", Samples.running(.linux))
                world.pose("Windows 11", Samples.running(.windows, paused: true))
            },
            Shot(name: "81-menu-bar-extra-template", scene: .menu(.menuBar(open: "Fedora template"))),
            Shot(name: "81-menu-machine-macos", scene: .menu(.machine)) { world in
                world.show("macOS Tahoe")
                world.pose("macOS Tahoe", Samples.running(.macos))
            },
            Shot(name: "81-menu-machine-stopped", scene: .menu(.machine)) { world in world.show("Ubuntu 24.04") },
            Shot(name: "81-menu-view", scene: .menu(.view)) { world in world.show("Ubuntu 24.04", tab: .snapshots) },
            Shot(name: "81-menu-view-macos", scene: .menu(.view)) { world in world.show("macOS Tahoe") },
            Shot(name: "81-menu-machine-running", scene: .menu(.machine)) { world in
                world.show("Ubuntu 24.04")
                world.pose("Ubuntu 24.04", Samples.running(.linux))
            },
            Shot(name: "82-sidebar-menu-stopped", scene: .menu(.sidebar("Windows 11"))),
            Shot(name: "83-sidebar-menu-running", scene: .menu(.sidebar("Ubuntu 24.04"))) { world in
                world.pose("Ubuntu 24.04", Samples.running(.linux))
            },
            Shot(name: "83-sidebar-menu-running-macos", scene: .menu(.sidebar("macOS Tahoe"))) { world in
                world.pose("macOS Tahoe", Samples.running(.macos))
            },
            Shot(name: "84-sidebar-menu-template", scene: .menu(.sidebar("Fedora template"))),
            // Quitting.
            Shot(name: "85-quit-machine-running", scene: .alert { AppDelegate.runningAlert(count: 1, canSuspend: true) }),
            Shot(name: "86-quit-machines-running", scene: .alert { AppDelegate.runningAlert(count: 2, canSuspend: false) }),
            Shot(name: "87-quit-disk-copying", scene: .alert { AppDelegate.unfinishedAlert(copying: true) }),
            Shot(name: "88-quit-download-unfinished", scene: .alert { AppDelegate.unfinishedAlert(copying: false) }),
            Shot(name: "89-quit-suspending", scene: .alert { AppDelegate.suspendingAlert() }),
        ]
        for (count, layouts) in [(1, [SnapshotsView.Layout.list]), (2, SnapshotsView.Layout.allCases),
                                 (5, SnapshotsView.Layout.allCases), (40, SnapshotsView.Layout.allCases)] {
            for layout in layouts {
                shots.append(Shot(name: "90-snapshots-\(count)-\(layout.rawValue)", scene: .main(height: 900)) { world in
                    world.snapshots(count, of: "Ubuntu 24.04", as: layout)
                })
            }
        }
        let attached: @MainActor (World) -> Void = { world in
            world.show("Ubuntu 24.04")
            var pose = Samples.running(.linux)
            (pose.pid, pose.address) = (.max, "address 10.0.2.15 nat joined=12")
            world.pose("Ubuntu 24.04", pose)
            let machine = world["Ubuntu 24.04"]
            world.library.noteLaunch(of: machine)
            let folder = world.library.folder
            let paths = ["virtio-win-0.1.266.iso", "Photos from the summer.img"].map { folder.appendingPathComponent($0).path }
            try? JSONEncoder().encode(DriveRecord(run: .max, attached: paths, writable: [paths[1]]))
                .write(to: world.library.driveFile(of: machine.id))
        }
        shots += [
            Shot(name: "a0-transfer-send", scene: .transfer { _, window in window.pose(.send) }),
            Shot(name: "a0-transfer-send-filled", scene: .transfer { world, window in
                window.pose(.send, macs: [Samples.longMac], machine: world[Samples.longName].id, typed: "123 456")
            }),
            Shot(name: "a0-transfer-sending", scene: .transfer { world, window in
                window.pose(.send, macs: [Samples.longMac], machine: world[Samples.longName].id, status: "Sending…",
                            progress: 0.4)
            }),
            Shot(name: "a0-transfer-sent", scene: .transfer { world, window in
                window.pose(.send, macs: [Samples.longMac], machine: world["Ubuntu 24.04"].id, status: """
                    “\(Samples.longMac)” has it. Keep the one here until it has been started there. This window says \
                    when, while it stays open on both Macs.
                    """)
            }),
            Shot(name: "a0-transfer-question", scene: .transfer { world, window in
                window.pose(.send, macs: ["Mac mini"], machine: world["Ubuntu 24.04"].id, asking: .init(
                    title: "Some things stay behind. Send it anyway?", yes: "Send It",
                    why: "The shared folder is not included.\n\nThe installer is not included."))
            }),
            Shot(name: "a1-transfer-receive", scene: .transfer { _, window in window.pose(.receive, code: "482913") }),
            Shot(name: "a1-transfer-receiving", scene: .transfer { _, window in
                window.pose(.receive, code: "482913", status: "Receiving…", progress: 0.7)
            }),
            Shot(name: "a1-transfer-arrived", scene: .transfer { world, window in
                let half = world.library.disks.appendingPathComponent(".incoming-51EE07AA")
                try? FileManager.default.createDirectory(at: half, withIntermediateDirectories: true)
                window.pose(.receive, code: "482913", status: """
                    It has arrived. Start it: the other Mac is told once it has run for half a minute.
                    """, arrived: world[Samples.longName].id)
            }),
            Shot(name: "a2-sent-note", scene: .main(width: 780, height: 600)) { world in
                world.show(Samples.longName)
                world.sent(Samples.longName, to: Samples.longMac)
            },
            Shot(name: "a2-sent-note-started") { world in
                world.show("Ubuntu 24.04")
                world.sent("Ubuntu 24.04", to: "Mac mini", started: true)
            },
            Shot(name: "a2-sent-start", scene: .alert {
                Library.sentStartQuestion(Library.sentStartWords(Samples.longName, to: Samples.longMac))
            }),
            Shot(name: "a3-x86", scene: .x86("Ubuntu 24.04") { $0.user = "sam" }) { world in
                world.pose("Ubuntu 24.04", Samples.running(.linux))
            },
            Shot(name: "a3-x86-small", scene: .x86(Samples.longName, width: 460, height: 360) { _ in }),
            Shot(name: "a3-x86-fex", scene: .x86("Ubuntu 24.04", width: 460, height: 900) { setup in
                (setup.user, setup.engine) = ("sam", .fex)
                setup.key = "/Users/sample/.ssh/id_ed25519_the_key_of_the_build_machines_in_the_attic"
                setup.pose(.running(.apply), log: Samples.x86Log)
            }) { world in
                var machine = world["Ubuntu 24.04"]
                machine.reach = .hostOnly
                world.library.update(machine)
                world.pose("Ubuntu 24.04", Samples.running(.linux))
            },
            Shot(name: "a3-x86-planned", scene: .x86("Ubuntu 24.04") { setup in
                setup.user = "sam"
                setup.pose(.succeeded(.plan), log: Samples.x86Log)
            }) { world in world.pose("Ubuntu 24.04", Samples.running(.linux)) },
            Shot(name: "a3-x86-failed", scene: .x86("Ubuntu 24.04", width: 460) { setup in
                setup.user = "sam"
                setup.pose(.failed(.apply, "sudo asks for a password in this machine"))
            }) { world in world.pose("Ubuntu 24.04", Samples.running(.linux)) },
            Shot(name: "a4-encrypt") { world in
                world.library.page = .overview
                world.library.asked = .encrypting("", again: "")
                world.library.creating = true
            },
            Shot(name: "a4-encrypt-small", scene: .main(width: 780, height: 600)) { world in
                world.library.page = .overview
                world.library.asked = .encrypting("a long password", again: "another")
                world.library.creating = true
            },
            Shot(name: "a5-unlock", scene: .alert { DiskAlerts.unlockQuestion(Samples.longName).alert }),
            Shot(name: "a5-change-password", scene: .alert { DiskAlerts.changeQuestion("Ubuntu 24.04", problem: nil).alert }),
            Shot(name: "a5-change-password-wrong", scene: .alert {
                DiskAlerts.changeQuestion(Samples.longName, problem: DiskPassword.refusal("short", again: "")).alert
            }),
            Shot(name: "a6-account") { world in
                world.library.page = .installers
                world.library.asked = .account(name: "", user: "", password: "", again: "")
            },
            Shot(name: "a6-account-small", scene: .main(width: 780, height: 600)) { world in
                world.library.page = .installers
                world.library.asked = .account(name: "Alexandria Featherstonehaugh-Cholmondeley", user: "root",
                                               password: "one", again: "two")
            },
            Shot(name: "a7-controller-small", scene: .main(width: 780, height: 1000)) { world in
                var machine = world["Windows 11"]
                machine.gamePad = .xinput
                machine.stealth = false
                world.library.update(machine)
                world.show("Windows 11", tab: .input)
            },
            Shot(name: "a8-light-and-fan", scene: .main(height: 1100)) { world in
                var machine = world["Ubuntu 24.04"]
                (machine.lightSensor, machine.fanNoise) = (true, true)
                world.library.update(machine)
                world.show("Ubuntu 24.04", tab: .display)
            },
            Shot(name: "a8-light-hidden-small", scene: .main(width: 780, height: 1300)) { world in
                var machine = world["Ubuntu 24.04"]
                machine.stealth = true
                world.library.update(machine)
                world.show("Ubuntu 24.04", tab: .display)
            },
        ]
        let suspending: @MainActor (World) -> Void = { world in
            var pose = Samples.running(.linux, paused: true)
            pose.suspending = true
            world.pose("Ubuntu 24.04", pose)
        }
        shots += [
            Shot(name: "90-snapshots-small-window-list", scene: .main(width: 780, height: 600)) {
                $0.snapshots(5, of: "Ubuntu 24.04")
            },
            Shot(name: "90-snapshots-small-window-tree", scene: .main(width: 780, height: 600)) {
                $0.snapshots(5, of: "Ubuntu 24.04", as: .tree)
            },
            Shot(name: "90-snapshots-large-window-tree", scene: .main(width: 1500, height: 1000)) {
                $0.snapshots(40, of: "Ubuntu 24.04", as: .tree)
            },
            Shot(name: "90-snapshots-running", scene: .main(height: 900)) {
                $0.snapshots(5, of: "Ubuntu 24.04", running: Samples.running(.linux))
            },
            Shot(name: "91-snapshot-rename") { world in
                world.snapshots(5, of: "Ubuntu 24.04")
                world.library.asked = .rename("before-postgres-17")
            },
            Shot(name: "92-fork", scene: .alert {
                Library.forkQuestion(Machine(name: "Ubuntu 24.04", system: .linux, disk: ""))
            }),
            Shot(name: "93-storage", scene: .storage(height: 1000)) { Samples.fillStorage(of: $0.library) },
            Shot(name: "93-storage-small", scene: .storage(width: 460, height: 420)) { Samples.fillStorage(of: $0.library) },
            Shot(name: "93-storage-nothing-spare", scene: .storage()),
            Shot(name: "94-drives-and-address", scene: .main(height: 2100), setUp: attached),
            Shot(name: "94-drives-and-address-small", scene: .main(width: 780, height: 2100), setUp: attached),
            Shot(name: "95-console-find", scene: .main(height: 800), setUp: { world in
                world.show("Ubuntu 24.04", tab: .console)
                world.pose("Ubuntu 24.04", Samples.running(.linux))
            }, then: { window in
                func find(in view: NSView) -> ConsoleNSTextView? {
                    (view as? ConsoleNSTextView) ?? view.subviews.lazy.compactMap { find(in: $0) }.first
                }
                let item = NSMenuItem()
                item.tag = NSTextFinder.Action.showFindInterface.rawValue
                guard let console = window.contentView.flatMap({ find(in: $0) }) else { return }
                console.performTextFinderAction(item)
                // The bar opens with what was last searched for anywhere on this Mac, which is nobody's to picture.
                func field(in view: NSView) -> NSSearchField? {
                    (view as? NSSearchField) ?? view.subviews.lazy.compactMap { field(in: $0) }.first
                }
                console.enclosingScrollView?.findBarView.flatMap { field(in: $0) }?.stringValue = "virtio"
            }),
            Shot(name: "96-shut-down-later") { world in
                attached(world)
                MenuBarWatch.shared.shutDownLater(world["Ubuntu 24.04"].id, .minutes(60), in: world.library)
            },
            Shot(name: "96-shut-down-later-small", scene: .main(width: 780, height: 600)) { world in
                attached(world)
                MenuBarWatch.shared.shutDownLater(world["Ubuntu 24.04"].id, .finished, in: world.library)
            },
            Shot(name: "97-more-menu", scene: .menu(.tools("Ubuntu 24.04", open: "Shut Down Later")), setUp: attached),
            Shot(name: "98-suspending-overview") { world in
                world.library.page = .overview
                suspending(world)
            },
            Shot(name: "98-suspending-page") { world in
                world.show("Ubuntu 24.04")
                suspending(world)
            },
            Shot(name: "98-suspending-menu-bar", scene: .menu(.menuBar(open: "Ubuntu 24.04")), setUp: suspending),
            Shot(name: "99-network", scene: .main(height: 900)) { $0.show("Ubuntu 24.04", tab: .network) },
            Shot(name: "99-network-small", scene: .main(width: 780, height: 900)) { $0.show("Ubuntu 24.04", tab: .network) },
            Shot(name: "99-network-private", scene: .main(width: 780, height: 900)) { world in
                for name in ["Ubuntu 24.04", "Windows 11", "Debian (testing)"] {
                    var machine = world[name]
                    machine.reach = .machines
                    world.library.update(machine)
                }
                world.show("Ubuntu 24.04", tab: .network)
            },
            Shot(name: "99-input", scene: .main(height: 1000)) { $0.show("Ubuntu 24.04", tab: .input) },
            Shot(name: "99-input-small", scene: .main(width: 780, height: 1000)) { $0.show("Ubuntu 24.04", tab: .input) },
            Shot(name: "99-overview-large", scene: .main(width: 1700, height: 1050), setUp: mixed),
            Shot(name: "99-overview-small", scene: .main(width: 780, height: 600), setUp: mixed),
        ]
        return shots
    }

    @Test func renderEveryScreen() async throws {
        let output = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_SNAPSHOTS"] ?? "")
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
        try #require(CGPreflightScreenCaptureAccess(), "Pictures of windows need the permission to record the screen.")
        let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("app-snapshots-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: scratch) }
        let suite = "notvm-app-snapshots-\(UUID().uuidString)"
        let store = try #require(UserDefaults(suiteName: suite))
        defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
        store.set(true, forKey: Settings.onboarded)
        // No Dock icon and never the active app: the pictures are taken without anything showing on the user's screen.
        NSApplication.shared.setActivationPolicy(.accessory)

        let only = (ProcessInfo.processInfo.environment["NOTVM_SNAPSHOTS_ONLY"] ?? "").split(separator: ",")
        for (index, shot) in Self.shots.enumerated() where only.isEmpty || only.contains(where: { shot.name.hasPrefix($0) }) {
            for scheme in [ColorScheme.light, .dark] {
                let name = "\(shot.name)-\(scheme == .dark ? "dark" : "light")"
                // A library of its own for each picture, so that nothing asked in one is still asked in the next.
                let folder = scratch.appendingPathComponent("\(index)-\(name)")
                let world = try World(folder: folder, machines: try Samples.machines(in: folder), store: store)
                shot.setUp(world)
                // The window server now and then loses a window just made; a second window is not lost.
                var taken: CGImage?
                for attempt in 1...3 where taken == nil {
                    do {
                        taken = try await picture(of: shot.scene, in: world, scheme: scheme, then: shot.then)
                    } catch where attempt < 3 {
                        print("\(name) failed, drawing it again: \(error)")
                    }
                }
                let image = try #require(taken, "\(name) could not be taken")
                let file = output.appendingPathComponent("\(name).png")
                let destination = try #require(
                    CGImageDestinationCreateWithURL(file as CFURL, UTType.png.identifier as CFString, 1, nil))
                CGImageDestinationAddImage(destination, image, nil)
                #expect(CGImageDestinationFinalize(destination), "\(file.lastPathComponent) was not written")
            }
        }
    }

    // MARK: - Taking a picture

    private func picture(
        of scene: Scene, in world: World, scheme: ColorScheme, then: (@MainActor (NSWindow) -> Void)? = nil
    ) async throws -> CGImage {
        switch scene {
        case .main(let width, let height):
            let view = ContentView()
                .environment(world.library)
                .environment(world.wifi)
                .environment(world.bluetooth)
                .environment(world.connections)
                .defaultAppStorage(world.store)
            // A machine's page hides the toolbar's background, which the app's scene hands to its window but a hosting
            // view in a window of our own does not.
            let machinePage = if case .machine = world.library.page { true } else { false }
            return try await capture(view, size: CGSize(width: width, height: height), scheme: scheme,
                                     transparentTitleBar: machinePage, then: then)
        case .storage(let width, let height):
            let view = StoragePage(now: { .now.addingTimeInterval(3600) }).environment(world.library).defaultAppStorage(world.store)
            return try await capture(view, size: CGSize(width: width, height: height), scheme: scheme, title: "Storage")
        case .transfer(let pose):
            let window = TransferWindow()
            pose(world, window)
            let view = TransferView(window).environment(world.library)
            return try await capture(view, size: nil, scheme: scheme, title: "Send to Another Mac")
        case .x86(let name, let width, let height, let pose):
            let setup = X86Setup()
            pose(setup)
            let view = X86SetupPage(machine: world[name], setup: setup).environment(world.library)
            return try await capture(view, size: CGSize(width: width, height: height), scheme: scheme,
                                     title: "x86-64 Programs: \(name)")
        case .wifiPassword(let network):
            let joining = world.wifi.networks.first { $0.name == network }
            let view = WiFiView(joining: joining, compact: true).environment(world.wifi).frame(width: 360)
            return try await capture(view, size: nil, scheme: scheme)
        case .connections:
            let view = ConnectionsView().environment(world.wifi).environment(world.bluetooth)
            return try await capture(view, size: nil, scheme: scheme)
        case .settings(let pane):
            world.store.set(pane.rawValue, forKey: Settings.pane)
            let view = SettingsView().environment(world.library).defaultAppStorage(world.store)
            return try await capture(view, size: nil, scheme: scheme, title: "Settings")
        case .menu(let source):
            let menu: NSMenu
            var open: String?
            switch source {
            case .menuBar(let name):
                menu = NSHostingMenu(rootView: MenuBarMenu().environment(world.library))
                open = name
            case .view:
                menu = NSHostingMenu(rootView: ViewMenuItems(library: world.library).defaultAppStorage(world.store))
            case .machine:
                menu = NSHostingMenu(rootView: MachineCommands(library: world.library).machineItems)
            case .tools(let name, let item):
                menu = NSHostingMenu(rootView: MachineToolsItems(library: world.library, machine: world[name]))
                open = item
            case .sidebar(let name):
                menu = NSHostingMenu(rootView: MachineMenu(machine: world[name]).environment(world.library))
            }
            menu.update()
            // Drawn in the process: the picture is all SwiftUI's own shapes and words.
            let renderer = ImageRenderer(content: MenuPicture(menu: menu, open: open).environment(\.colorScheme, scheme))
            renderer.scale = 2
            return try #require(renderer.cgImage)
        case .alert(let make):
            let alert = make()
            alert.window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            alert.layout()
            defer { alert.window.close() }
            return try await take(alert.window)
        }
    }

    /// Show `view` in a window of `size`, or of its own size, beneath the desktop picture, and take the window as the Mac draws it.
    private func capture(
        _ view: some View, size: CGSize?, scheme: ColorScheme, title: String? = nil, transparentTitleBar: Bool = false,
        then: (@MainActor (NSWindow) -> Void)? = nil
    ) async throws -> CGImage {
        let host = NSHostingView(rootView: view.environment(\.controlActiveState, .key).environment(\.appearsActive, true))
        host.sceneBridgingOptions = [.toolbars, .title]
        let style: NSWindow.StyleMask = size == nil
            ? [.titled, .closable] : [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
        let window = OffDisplayWindow(contentRect: CGRect(origin: .zero, size: size ?? CGSize(width: 400, height: 300)),
                           styleMask: style, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
        window.titlebarAppearsTransparent = transparentTitleBar
        if let title { window.title = title }
        window.contentView = host
        if size == nil { window.setContentSize(host.fittingSize) }
        defer { window.close() }
        return try await take(window, then: then)
    }

    /// Take `window`, kept beneath the desktop picture, as the Mac draws it.
    private func take(_ window: NSWindow, then: (@MainActor (NSWindow) -> Void)? = nil) async throws -> CGImage {
        window.animationBehavior = .none
        // It sits on the main display but beneath the desktop picture, where the user never sees it and the screen
        // recorder still can, and never takes the keyboard or the mouse.
        window.level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.desktopWindow)) - 1)
        window.ignoresMouseEvents = true
        window.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
        window.alphaValue = 0
        let screen = NSScreen.screens.first?.frame ?? .zero
        window.setFrameOrigin(CGPoint(x: screen.minX + 40, y: screen.minY + 40))
        window.orderFrontRegardless()
        window.alphaValue = 1
        // It draws as a window in the background, as the app is never brought to the front: the user's focus stays
        // where it is. Long enough for pages to rise in, sheets to slide down and alerts to settle.
        try await Task.sleep(for: .seconds(1.6))
        if let then {
            then(window)
            try await Task.sleep(for: .seconds(0.8))
        }
        let configuration = SCStreamConfiguration()
        let scale = window.backingScaleFactor
        configuration.width = Int(window.frame.width * scale)
        configuration.height = Int(window.frame.height * scale)
        configuration.showsCursor = false
        configuration.ignoreShadowsSingleWindow = true
        // The window server now and then fails to start a capture; it does a moment later.
        for attempt in 1... {
            do {
                let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
                let mine = try #require(content.windows.first { $0.windowID == CGWindowID(window.windowNumber) })
                return try await SCScreenshotManager.captureImage(
                    contentFilter: SCContentFilter(desktopIndependentWindow: mine), configuration: configuration)
            } catch where attempt < 6 {
                print("capture failed, trying again: \(error.localizedDescription)")
                try await Task.sleep(for: .seconds(2))
            }
        }
        fatalError("unreachable")
    }
}

// MARK: - Menus

/// A menu's items as SwiftUI hands them to AppKit, drawn as a menu, and beside it the submenu of `open`.
private struct MenuPicture: View {
    struct Row: Identifiable {
        let id: Int
        let title: String
        let enabled: Bool
        let separator: Bool
        let submenu: Bool
        let shortcut: String
        let checked: Bool
    }

    let menu: NSMenu
    let open: String?

    /// The item whose submenu is shown open, and where it is in the menu.
    private var opened: (place: Int, menu: NSMenu)? {
        guard let open, let place = menu.items.firstIndex(where: { $0.title.hasPrefix(open) }),
              let submenu = menu.items[place].submenu else { return nil }
        submenu.update()
        return (place, submenu)
    }

    var body: some View {
        HStack(alignment: .top, spacing: 4) {
            panel(Self.rows(of: menu), highlighted: open)
            if let opened {
                panel(Self.rows(of: opened.menu), highlighted: nil).padding(.top, CGFloat(opened.place) * 24)
            }
        }
        .padding(28)
        .background(Color(nsColor: .underPageBackgroundColor))
    }

    private func panel(_ rows: [Row], highlighted: String?) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(rows) { row in
                if row.separator {
                    Rectangle().fill(.separator).frame(height: 1).padding(.vertical, 5).padding(.horizontal, 10)
                } else {
                    let lit = highlighted.map { row.title.hasPrefix($0) } == true
                    HStack {
                        if rows.contains(where: \.checked) {
                            Image(systemName: "checkmark").font(.caption.bold()).opacity(row.checked ? 1 : 0)
                        }
                        Text(row.title)
                        Spacer(minLength: 24)
                        Text(row.shortcut).foregroundStyle(lit ? AnyShapeStyle(.white) : AnyShapeStyle(.secondary))
                        if row.submenu { Image(systemName: "chevron.right").font(.caption.bold()) }
                    }
                    .foregroundStyle(lit ? AnyShapeStyle(.white) : row.enabled ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
                    .padding(.horizontal, 10)
                    .frame(height: 24)
                    .background {
                        if lit { RoundedRectangle(cornerRadius: 6).fill(Color.accentColor) }
                    }
                    .padding(.horizontal, 5)
                }
            }
        }
        .font(.system(size: 13))
        .padding(.vertical, 5)
        .frame(minWidth: 220, alignment: .leading)
        .fixedSize()
        .background(Color(nsColor: .windowBackgroundColor), in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.separator, lineWidth: 0.5))
        .shadow(color: .black.opacity(0.2), radius: 12, y: 6)
    }

    static func rows(of menu: NSMenu) -> [Row] {
        menu.items.enumerated().filter { !$0.element.isHidden }.map { index, item in
            var shortcut = ""
            if !item.keyEquivalent.isEmpty {
                let flags = item.keyEquivalentModifierMask
                shortcut = (flags.contains(.control) ? "⌃" : "") + (flags.contains(.option) ? "⌥" : "")
                    + (flags.contains(.shift) ? "⇧" : "") + (flags.contains(.command) ? "⌘" : "")
                    + (item.keyEquivalent == "\r" ? "↩" : item.keyEquivalent.uppercased())
            }
            return Row(id: index, title: item.title, enabled: item.isEnabled, separator: item.isSeparatorItem,
                       submenu: item.submenu != nil, shortcut: shortcut, checked: item.state == .on)
        }
    }
}

// MARK: - Made-up machines

enum Samples {
    /// The machines of the pictures, with disks in `folder` that take no room but the little written to them.
    @MainActor
    static func machines(in folder: URL) throws -> [Machine] {
        let disks = folder.appendingPathComponent("Disks")
        func disk(_ name: String, _ gigabytes: Int, _ written: Int, suspended: Bool = false) throws -> String {
            let url = disks.appendingPathComponent(name).standardizedFileURL
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(repeating: 0xA5, count: written).write(to: url)
            let file = try FileHandle(forWritingTo: url)
            try file.truncate(atOffset: UInt64(gigabytes) << 30)
            try file.close()
            if suspended {
                try Data(repeating: 1, count: 4096).write(to: URL(fileURLWithPath: Library.savedState(of: url.path)))
            }
            return url.path
        }
        let shared = folder.appendingPathComponent("Shared/Projects")
        try FileManager.default.createDirectory(at: shared, withIntermediateDirectories: true)

        var ubuntu = Machine(name: "Ubuntu 24.04", system: .linux, disk: try disk("3F2A9C14.img", 64, 6 << 20))
        (ubuntu.cpus, ubuntu.memoryGB, ubuntu.width, ubuntu.height) = (4, 8, 2560, 1600)
        ubuntu.installer = folder.appendingPathComponent("Installers/ubuntu-24.04.3-live-server-arm64.iso").path
        ubuntu.share = shared.path
        ubuntu.shareWritable = true
        ubuntu.helper = true
        ubuntu.returnMemory = true
        ubuntu.acceleration = true
        ubuntu.identity = Identity(model: "Framework Laptop 13")
        ubuntu.notes = "API work. Postgres on 5432, forwarded."
        ubuntu.developer = Machine.Developer(forward: "2222:22, 5432:5432")

        var windows = Machine(name: "Windows 11", system: .windows, disk: try disk("8D41E0B7.img", 128, 3 << 20))
        (windows.cpus, windows.memoryGB) = (6, 8)
        windows.stealth = true
        windows.identity = Identity(model: "Dell XPS 15")
        windows.downloadLimit = 50

        var mac = Machine(name: "macOS Tahoe", system: .macos, disk: try disk("C07B5D22.img", 96, 2 << 20))
        (mac.cpus, mac.memoryGB, mac.width, mac.height) = (4, 8, 1920, 1200)

        var debian = Machine(name: "Debian (testing)", system: .linux,
                             disk: try disk("51EE07AA.img", 32, 1 << 20, suspended: true))
        (debian.cpus, debian.memoryGB) = (2, 4)

        var fedora = Machine(name: "Fedora template", system: .linux, disk: try disk("A9D3F160.img", 48, 1 << 20))
        (fedora.cpus, fedora.memoryGB, fedora.template) = (4, 6, true)

        var alpine = Machine(name: "Trying alpine-standard-3.21.2-aarch64", system: .custom,
                             disk: try disk("E2C871D0.img", 64, 1 << 20))
        (alpine.cpus, alpine.memoryGB, alpine.disposable, alpine.throwaway) = (2, 2, true, true)
        alpine.installer = folder.appendingPathComponent("Throwaways/E2C871D0.iso").path

        // A disk the app was pointed at, rather than one it made.
        var kali = Machine(name: "Kali (external disk)", system: .linux,
                           disk: try disk("../External/kali-linux-2026.4-arm64.img", 80, 1 << 20))
        (kali.cpus, kali.memoryGB) = (4, 4)

        return [ubuntu, windows, mac, debian, fedora, alpine, kali]
    }

    /// Disks no machine lists, installers and what is left of an import, in the library's folder.
    @MainActor
    static func fillStorage(of library: Library) {
        for (path, written) in [
            ("Disks/Old Debian test.img", 9 << 20), ("Disks/7C19AE02-41BB-4C0E-9A55-2B1F6E0D9A77.img", 4 << 20),
            ("Installers/debian-13.2.0-arm64-netinst.iso", 7 << 20),
            ("Installers/ubuntu-24.04.3-live-server-arm64.iso", 12 << 20), ("Disks/.import-51EE07AA/disk.img", 2 << 20),
        ] {
            let file = library.folder.appendingPathComponent(path)
            try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? Data(repeating: 0xA5, count: written).write(to: file)
        }
    }

    /// A machine's screen, drawn as the welcome draws one.
    @MainActor
    static func screen(_ system: Machine.System) -> NSImage {
        let size = CGSize(width: 960, height: 600)
        let mode: GuestScreen.Mode = system == .linux ? .windows : .desktop
        let renderer = ImageRenderer(
            content: GuestScreenView(screen: GuestScreen(system: system, mode: mode), size: size)
                .environment(\.stillFrame, true))
        renderer.scale = 1
        return renderer.nsImage ?? NSImage(size: size)
    }

    /// A minute of a machine at work.
    static func usage(cpus: Int, memoryGB: Int) -> [Usage] {
        (0..<Library.historyLength).map { second in
            let t = Double(second)
            let load = 0.35 + 0.25 * sin(t / 5) + 0.15 * sin(t / 1.7) + (second > 40 ? 0.2 : 0)
            let memory = Double(memoryGB) * (0.42 + 0.12 * min(1, t / 30))
            return Usage(cores: max(0.05, load) * Double(cpus) * 0.6, memory: UInt64(memory * Double(1 << 30)))
        }
    }

    @MainActor
    static func running(_ system: Machine.System, paused: Bool = false) -> Library.Pose {
        // A paused one is told from a running one by what its process answers, and 0 is nobody's to answer.
        .init(running: true, paused: paused, pid: paused ? .max : 0, usage: usage(cpus: 4, memoryGB: 8),
              since: Date.now.addingTimeInterval(-(3600 + 23 * 60 + 7)), picture: screen(system), console: bootConsole)
    }

    static let snapshots = ["fresh-install", "before-postgres-17", "2026-12-12_18.40.03", "before-restore"]

    /// The longest names there are among these machines, and of a Mac one is sent to.
    static let longName = "Trying alpine-standard-3.21.2-aarch64"
    static let longMac = "Alexandria Featherstonehaugh’s MacBook Pro (16-inch)"

    static let x86Log = """
        x86-setup: Ubuntu 24.04.1 LTS on aarch64, kernel 6.8.0-49-generic
        x86-setup: would add the package archive ppa:fex-emu/fex and its signing key to this machine
        x86-setup: would install fex-emu-armv8.4 fex-emu-binfmt32 fex-emu-binfmt64
        x86-setup: would fetch an x86-64 file system into /home/sam/.fex-emu/RootFS
        """

    static let networks: [(name: String, signal: Int, secured: Bool)] = [
        ("Harbour", -48, true), ("Lighthouse 5G", -57, true), ("Café Pier Guest", -66, false),
        ("DIRECT-7F-HP OfficeJet", -71, true), ("Neighbours", -82, true),
    ]

    static let devices: [(name: String, symbol: String, connected: Bool)] = [
        ("Magic Keyboard", "keyboard", true), ("MX Master 3S", "computermouse", true), ("AirPods Pro", "headphones", false),
        ("Sam’s iPhone", "iphone", false),
    ]

    static func offer(_ file: String, _ megabytes: Int64, kept: Bool = false) -> Downloads.Offer {
        Downloads.Offer(file: file, url: URL(string: "https://example.invalid/\(file)")!, checksum: nil,
                        bytes: megabytes * 1_000_000, kept: kept)
    }

    static let bootConsole = """
        [    0.000000] Booting Linux on physical CPU 0x0000000000 [0x610f0000]
        [    0.000000] Linux version 6.8.0-49-generic (buildd@bos03-arm64-022) (aarch64-linux-gnu-gcc-13)
        [    0.000000] efi: EFI v2.7 by notvm
        [    0.000000] Machine model: Framework Laptop 13
        [    0.412318] virtio_blk virtio1: [vda] 134217728 512-byte logical blocks (68.7 GB/64.0 GiB)
        [    1.093112] EXT4-fs (vda2): mounted filesystem 8c1f0b5e-6d7e-4b0b-9a8e-3f0e2b6b7d11 ro
        [    2.551004] systemd[1]: Hostname set to <api-box>.
        [    3.870221] cloud-init[612]: Cloud-init v. 24.3.1 finished
        Ubuntu 24.04.1 LTS api-box ttyAMA0

        api-box login:
        """

    static let debianConsole = """
        [    0.000000] Booting Linux on physical CPU 0x0000000000 [0x610f0000]
        [    0.000000] Linux version 6.12.6-arm64 (debian-kernel@lists.debian.org) (gcc-14 (Debian 14.2.0-11) 14.2.0)
        [    0.000000] efi: EFI v2.7 by notvm
        [    0.389120] virtio_blk virtio1: [vda] 67108864 512-byte logical blocks (34.4 GB/32.0 GiB)
        [    1.204551] EXT4-fs (vda2): mounted filesystem 51ee07aa-2c1d-4f7b-8e0a-6d2b9f3c4a10 ro
        [    2.118430] systemd[1]: Hostname set to <trixie>.
        Debian GNU/Linux trixie/sid trixie ttyAMA0

        trixie login: dev
        dev@trixie:~$ sudo apt full-upgrade
        """

    static let crashReport = "3F2A9C14.img-2026-12-13-091502.txt"

    static let crashConsole = bootConsole + """

        [ 4127.338810] watchdog: BUG: soft lockup - CPU#2 stuck for 26s! [kworker/2:1:1187]
        cpu2: unhandled exception class 0x20 esr=0x82000086 pc=0xffff80008123a5f4 far=0xffff80008123a5f4
        [notvm] a crash report is in /Users/sample/Library/Logs/notvm/\(crashReport)
        """
}

/// A window that keeps the size and place it is given: AppKit moves and shrinks a titled window to fit the display when it
/// is ordered in, which would cut a picture of a whole page short. What keeps it out of sight is its level, in `take`.
final class OffDisplayWindow: NSWindow {
    // Drawn as the window in use, as the user would have it: AppKit asks the window these before it colours its buttons
    // and the prominent button. They only answer how to draw; the app is never brought to the front and no key reaches it.
    // The names are AppKit's own and private; were they to go, the pictures would show the window at rest.
    @objc(_hasKeyAppearance) func hasKeyLook() -> Bool { true }
    @objc(_hasMainAppearance) func hasMainLook() -> Bool { true }
    @objc(_hasActiveAppearance) func hasActiveLook() -> Bool { true }
    @objc(_hasActiveControls) func hasActiveControlsLook() -> Bool { true }
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
}
