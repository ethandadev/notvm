import Foundation

/// Easing machines off when the Mac is hot or in Low Power Mode, by the means the battery saver already uses: the
/// machine keeps to the efficiency cores, and goes back to its own choice when the Mac is well again.
enum CorePressure {
    /// Whether the Mac is in need of its machines being quiet: macOS says it is running hot (serious, critical), or the
    /// person has asked it to save power.
    static func isUnderPressure(thermal: ProcessInfo.ThermalState, lowPower: Bool) -> Bool {
        lowPower || thermal == .serious || thermal == .critical
    }

    /// Whether `machine` is to be eased off. A machine the person has put on the performance cores is left there,
    /// and one run by Apple's engine has no way of being asked.
    static func applies(to machine: Machine, enabled: Bool) -> Bool {
        enabled && machine.hasControls && machine.cores != .performance
    }

    /// What the machine should be told: that the Mac is under pressure, or not.
    static func wanted(for machine: Machine, thermal: ProcessInfo.ThermalState, lowPower: Bool, enabled: Bool) -> Bool {
        applies(to: machine, enabled: enabled) && isUnderPressure(thermal: thermal, lowPower: lowPower)
    }

    /// Whether the person has the app do this. On until it is turned off.
    static var enabled: Bool { UserDefaults.standard.object(forKey: Settings.easeOff) as? Bool ?? true }
}

extension Library {
    /// Tell each running machine whether the Mac is under pressure, when that has changed since it was last told. A
    /// machine is told once it answers, and told again only if it did not.
    func easeMachines(
        thermal: ProcessInfo.ThermalState = ProcessInfo.processInfo.thermalState,
        lowPower: Bool = ProcessInfo.processInfo.isLowPowerModeEnabled
    ) {
        guard !stillLife else { return }
        for id in told.keys where !running.contains(id) { told[id] = nil }
        for machine in machines where running.contains(machine.id) && statuses[machine.id] != nil {
            let want = CorePressure.wanted(for: machine, thermal: thermal, lowPower: lowPower, enabled: CorePressure.enabled)
            // A machine that has not been told anything is on its own choice, which is what "not under pressure" means.
            guard (told[machine.id] ?? false) != want else {
                told[machine.id] = want
                continue
            }
            told[machine.id] = want
            let (id, disk) = (machine.id, machine.disk)
            Task {
                let answer = await Task.detached { Control.ask(disk, "pressure \(want ? "on" : "off")") }.value
                // No answer at all: ask again at the next look. Any answer, even a refusal from an older notvm, is final.
                if answer == nil { told[id] = nil }
            }
        }
    }
}
