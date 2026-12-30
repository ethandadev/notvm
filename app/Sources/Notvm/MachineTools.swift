import SwiftUI

/// The smaller things done to a running machine, at the far end of the window's toolbar: the two used most as buttons,
/// the rest in words in a menu.
struct MachineTools: ToolbarContent {
    let library: Library
    let machine: Machine

    var body: some ToolbarContent {
        // With no title in the toolbar, these would otherwise sit against Mac Connections.
        ToolbarSpacer(.flexible)
        // Each reads what it needs by itself, so that what changes every second does not rebuild the toolbar.
        ToolbarItemGroup { MachineToolButtons(library: library, machine: machine) }
        ToolbarSpacer(.fixed)
        ToolbarItem { MachineToolsMenu(library: library, machine: machine) }
    }
}

private struct MachineToolButtons: View {
    let library: Library
    let machine: Machine

    var body: some View {
        // With the command palette or the large preview up, nothing of the window behind it is to be reached.
        let covered = library.showingPalette || library.previewing != nil
        Button("Enter Immersive Mode", systemImage: "arrow.up.left.and.arrow.down.right") {
            library.enterImmersive(machine.id)
        }
        .disabled(library.statuses[machine.id]?.paused == true || covered)
        .help("Enter Immersive Mode. \(machine.immersiveChoices().shortcut(.immersive).label) brings the Mac back.")
        .accessibilityHidden(true, isEnabled: covered)
        Button("Copy Screenshot", systemImage: "camera") { library.copyScreenshot(of: machine.id) }
            .disabled(covered)
            .help("Copy Screenshot")
            .accessibilityHidden(true, isEnabled: covered)
    }
}

private struct MachineToolsMenu: View {
    let library: Library
    let machine: Machine

    var body: some View {
        Menu("More", systemImage: "ellipsis") {
            MachineToolsItems(library: library, machine: machine)
        }
        .menuIndicator(.hidden)
        .disabled(library.showingPalette || library.previewing != nil)
        .help("More for this machine")
        .accessibilityHidden(true, isEnabled: library.showingPalette || library.previewing != nil)
    }
}

/// What the More menu holds, by itself so that a test can read it.
struct MachineToolsItems: View {
    let library: Library
    let machine: Machine

    var body: some View {
        let paused = library.statuses[machine.id]?.paused == true
        let floating = library.floating == machine.id
        Button("Type Clipboard into Machine", systemImage: "list.clipboard") { library.typeClipboard(into: machine.id) }
            .disabled(paused)
        SendCopiedButton(library: library, machine: machine)
        // Not the Mac's Command symbol: this is a PC's chord.
        Button("Send Control-Alt-Delete", systemImage: "keyboard") { library.sendControlAltDelete(machine.id) }
            .disabled(paused)
        SendKeysMenu(library: library, machine: machine)
        MuteButton(library: library, machine: machine.id)
        VolumeMenu(library: library, machine: machine.id)
        UnpluggedButton(library: library, machine: machine.id)
        Button(floating ? "Close Small Window" : "Float Small Window", systemImage: floating ? "pip.exit" : "pip.enter") {
            library.toggleFloating(machine.id)
        }
        KeepOnTopButton(library: library, machine: machine)
        Divider()
        LiveScreenButton(library: library, machine: machine)
        Button("Save Screenshot…", systemImage: "square.and.arrow.down") { library.saveScreenshot(of: machine.id) }
        if let take = Recordings.shared.active[machine.id] {
            if machine.monitorCount > 1 {
                Button("Stop Recording Display \(take.display)", systemImage: "stop.circle") {
                    library.stopRecording(of: machine.id)
                }
                // Shown dimmed: a machine films one monitor at a time.
                recordItems.disabled(true).help("A machine records one display at a time")
            } else {
                Button("Stop Recording the Screen", systemImage: "stop.circle") { library.stopRecording(of: machine.id) }
            }
        } else {
            recordItems.help("Film the machine’s screen").disabled(paused)
        }
        Divider()
        ShutdownLaterMenu(library: library, machine: machine)
        Button("Fork…", systemImage: "arrow.triangle.branch") { library.forkWithAlert(machine.id) }
            .disabled(library.busy.contains(machine.id))
        if machine.canForwardPorts {
            Divider()
            if machine.sshPort != nil {
                Button("Copy ssh Command", systemImage: "doc.on.clipboard") { library.copySSHCommand(of: machine) }
                Button("Open ssh in Terminal", systemImage: "terminal") { library.openSSH(of: machine) }
            } else {
                // The page asks, as it does for the menu bar.
                Button("Set Up SSH…", systemImage: "terminal") { library.sshAsked = machine.id }
            }
        }
    }

    private var recordItems: some View {
        Group {
            Button("Record the Screen…", systemImage: "record.circle") {
                library.startRecording(of: machine.id, sound: false)
            }
            Button("Record the Screen with Sound…", systemImage: "record.circle") {
                library.startRecording(of: machine.id, sound: true)
            }
        }
    }
}
