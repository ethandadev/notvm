import SwiftUI

/// The Input part of a machine's page.
extension MachineView {
    @ViewBuilder var inputTab: some View {
        Section("Keyboard") {
            Picker("Layout inside the machine", selection: layout) {
                ForEach(Machine.Keyboard.layouts(for: machine.system), id: \.id) { Text($0.name).tag($0.id) }
                if let own = machine.keyboard?.layout,
                   !Machine.Keyboard.layouts(for: machine.system).contains(where: { $0.id == own }) {
                    Text(verbatim: own).tag(own)
                }
            }
            caption("Choose the layout set inside the machine, so that pasted text comes out as written.")
            Toggle("Type what this Mac’s keys show", isOn: byCharacter)
            caption("The machine gets the character a key types on this Mac, rather than the key’s place.")
        }
        if machine.hasUSB {
            Section {
                Toggle("Game controller", isOn: unsetWhenOff(\.gamepad))
                    .disabled(!machine.canHaveGamepad)
                if machine.canHaveGamepad {
                    caption("A USB gamepad in the machine follows the controller connected to this Mac while the machine’s window is in front.")
                } else {
                    caption("A machine that hides that it is virtual has no gamepad.")
                }
                if machine.canHaveFingerprintReader {
                    Toggle("Fingerprint reader (Touch ID)", isOn: unsetWhenOff(\.fingerprint))
                    caption("Linux in the machine can ask for your Touch ID as a fingerprint, and learns only whether it was you; the machine runs outside the sandbox.")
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
