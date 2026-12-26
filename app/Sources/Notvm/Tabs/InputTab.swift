import SwiftUI

/// The Input part of a machine's page.
extension MachineView {
    @ViewBuilder var inputTab: some View {
        Section("Keyboard") {
            Picker(selection: layout) {
                ForEach(Machine.Keyboard.layouts(for: machine.system), id: \.id) { Text($0.name).tag($0.id) }
                if let own = machine.keyboard?.layout,
                   !Machine.Keyboard.layouts(for: machine.system).contains(where: { $0.id == own }) {
                    Text(verbatim: own).tag(own)
                }
            } label: {
                Text("Layout inside the machine")
                Text("Choose the layout set inside the machine, so that pasted text comes out as written.")
            }
            Toggle(isOn: byCharacter) {
                Text("Type what this Mac’s keys show")
                Text("The machine gets the character a key types on this Mac, rather than the key’s place.")
            }
        }
        Section("Pointer") {
            Toggle(isOn: flag(\.touchpad)) {
                Text("Trackpad as a touchpad")
                Text("Gestures work inside the machine. Captures the pointer.")
            }
                .disabled(!machine.canHaveTouchpad)
            Toggle(isOn: flag(\.captureMouse)) {
                Text("Capture the mouse")
                Text("For games and old systems.")
            }
                .disabled(machine.touchpad == true && machine.canHaveTouchpad)
        }
        .disabled(frozen)
        if machine.hasUSB {
            Section {
                Picker(selection: gamePad) {
                    Text("None").tag(Machine.GamePad.none)
                    Text("Ordinary").tag(Machine.GamePad.ordinary)
                    Text("Xbox 360, with rumble").tag(Machine.GamePad.xinput)
                } label: {
                    Text("Game controller")
                    if !machine.canHaveGamepad {
                        Text("A machine that hides that it is virtual has no game controller.")
                    } else if machine.gamePad == .xinput {
                        Text("Seen as an Xbox 360 controller, which games on Windows expect.")
                    } else if machine.gamePad == .none {
                        Text("Choose a kind to use this Mac’s controller in the machine.")
                    } else {
                        Text("The controller connected to this Mac works in the machine while its window is in front.")
                    }
                }
                    .disabled(!machine.canHaveGamepad)
                if machine.canHaveFingerprintReader {
                    Toggle(isOn: unsetWhenOff(\.fingerprint)) {
                        Text("Fingerprint reader (Touch ID)")
                        Text("Linux in the machine can ask for your Touch ID, and learns only whether it was you. The machine then runs outside the sandbox.")
                    }
                }
            } header: {
                Text("Devices")
            }
            .disabled(frozen)
        }
    }

    /// Nil, rather than false, when off, so that turning a device on and off again is no change to the hardware.
    private func unsetWhenOff(_ key: WritableKeyPath<Machine, Bool?>) -> Binding<Bool> {
        Binding { machine[keyPath: key] == true } set: { machine[keyPath: key] = $0 ? true : nil }
    }

    private var gamePad: Binding<Machine.GamePad> {
        Binding { machine.gamePad } set: { machine.gamePad = $0 }
    }

    private var layout: Binding<String> {
        Binding {
            machine.keyboard?.layout ?? "us"
        } set: {
            changeKeyboard(layout: $0 == "us" ? nil : $0, byCharacter: machine.keyboard?.byCharacter)
        }
    }

    private var byCharacter: Binding<Bool> {
        Binding {
            machine.keyboard?.byCharacter == true
        } set: {
            changeKeyboard(layout: machine.keyboard?.layout, byCharacter: $0 ? true : nil)
        }
    }

    private func changeKeyboard(layout: String?, byCharacter: Bool?) {
        let keyboard = Machine.Keyboard(layout: layout, byCharacter: byCharacter)
        machine.keyboard = keyboard == Machine.Keyboard() ? nil : keyboard
    }
}
