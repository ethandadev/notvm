import SwiftUI

/// The Display part of a machine's page.
extension MachineView {
    @ViewBuilder var displayTab: some View {
                Section("Display and sound") {
                    Group {
                        Picker("Resolution", selection: size) {
                            ForEach(ScreenSize.all) { Text($0.label).tag($0) }
                            if let own = ScreenSize.ofThisMac, !ScreenSize.all.contains(own) {
                                Text("\(own.label) (this display)").tag(own)
                            }
                        }
                        Toggle("Sound", isOn: $machine.sound)
                        Toggle("Microphone (the machine can hear you)", isOn: flag(\.microphone))
                            .disabled(!machine.sound)
                        if machine.system != .macos {
                            Toggle("Camera (the machine can see you)", isOn: flag(\.camera))
                                .disabled(!machine.hasUSB)
                        }
                    }
                    .disabled(frozen)
                    Toggle("Start in full screen", isOn: flag(\.fullScreen))
                    Toggle("Setup screen at start (F2 or Delete)", isOn: Binding(
                        get: { machine.setupScreen != false },
                        set: { machine.setupScreen = $0 ? nil : false }))
                    if machine.system != .macos {
                        Toggle("Trackpad as a touchpad (gestures; captures the pointer)", isOn: flag(\.touchpad))
                        Toggle("Capture the mouse (for games and old systems)", isOn: flag(\.captureMouse))
                            .disabled(machine.touchpad == true)
                        Group {
                            if machine.system != .windows {
                                Toggle("Virtual graphics card (needed for a desktop)", isOn: $machine.graphics)
                                Toggle("3D acceleration (experimental)", isOn: $machine.acceleration)
                                    .disabled(!machine.graphics)
                                Toggle("Vulkan (experimental, Linux)", isOn: flag(\.vulkan))
                                    .disabled(!machine.graphics || !machine.acceleration)
                            } else {
                                LabeledContent("3D acceleration", value: "No Windows driver")
                            }
                        }
                        .disabled(frozen)
                    }
                }
                if machine.system != .macos {
                    ImmersiveSettings(startsImmersive: flag(\.immersive), choices: immersion)
                }
    }

    private var immersion: Binding<ImmersiveChoices> {
        Binding { machine.immersiveChoices() } set: { machine.immersion = $0 }
    }

    private var size: Binding<ScreenSize> {
        Binding {
            ScreenSize(width: machine.width, height: machine.height)
        } set: {
            (machine.width, machine.height) = ($0.width, $0.height)
        }
    }
}
