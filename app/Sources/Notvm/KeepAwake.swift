import Foundation

/// Whether the Mac is to be kept awake for the machines that run.
enum KeepAwake {
    /// Asked every second, and so the battery is read only when the answer turns on it.
    @MainActor static func isWanted(for running: Set<UUID>) -> Bool {
        isWanted(running: !running.isEmpty, asked: UserDefaults.app.bool(forKey: Settings.keepAwake),
                 onlyPluggedIn: UserDefaults.app.bool(forKey: Settings.keepAwakePluggedIn),
                 onBattery: MacSuspend.onBattery())
    }

    /// A machine runs and it was asked for, unless that was only while plugged in and the Mac is on its battery.
    static func isWanted(running: Bool, asked: Bool, onlyPluggedIn: Bool, onBattery: @autoclosure () -> Bool) -> Bool {
        running && asked && !(onlyPluggedIn && onBattery())
    }
}
