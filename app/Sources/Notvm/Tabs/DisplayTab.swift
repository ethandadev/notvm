import SwiftUI

/// The Display part of a machine's page.
extension MachineView {
    private var lightSensor: some View {
        Toggle(isOn: flag(\.lightSensor)) {
            Text("Light sensor")
            if machine.hidden {
                Text("A machine that hides that it is virtual has no light sensor.")
            } else if !machine.hasHardwareForLightSensor {
                Text("Only machines made with notvm 1.4 or later can have it.")
            } else {
                Text("The machine sees how bright it is around this Mac, for its automatic brightness.")
            }
        }
        .disabled(!machine.canHaveLightSensor || !machine.hasHardwareForLightSensor)
    }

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
                    if machine.system != .macos {
                        Toggle(isOn: flag(\.fanNoise)) {
                            Text("Fan noise")
                            Text("Hear a laptop’s fan on this Mac when the machine works hard.")
                        }
                        if HostLight.readable { lightSensor.disabled(frozen) }
                    }
                    Toggle("Start in full screen", isOn: flag(\.fullScreen))
                    Toggle("Setup screen at start (F2 or Delete)", isOn: Binding(
                        get: { machine.setupScreen != false },
                        set: { machine.setupScreen = $0 ? nil : false }))
                    if machine.system != .macos {
                        Group {
                            if machine.system != .windows {
                                Toggle("Virtual graphics card (needed for a desktop)", isOn: $machine.graphics)
                                Toggle("3D acceleration (experimental)", isOn: $machine.acceleration)
                                    .disabled(!machine.graphics)
                                Toggle("Vulkan (experimental, Linux)", isOn: flag(\.vulkan))
                                    .disabled(!machine.graphics || !machine.acceleration)
                                Picker("Monitors", selection: monitors) {
                                    ForEach(1...Machine.mostMonitors, id: \.self) { Text(verbatim: "\($0)").tag($0) }
                                }
                                .disabled(!machine.showsGraphicsAdapter)
                                .help("Each monitor has a window of its own, which can fill a display of this Mac’s")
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

    private var monitors: Binding<Int> {
        Binding { min(max(machine.monitors ?? 1, 1), Machine.mostMonitors) } set: { machine.monitors = $0 == 1 ? nil : $0 }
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
