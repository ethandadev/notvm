import Foundation

/// Whether the Mac is to be kept awake for the machines that run.
enum KeepAwake {
    @MainActor static func isWanted(for running: Set<UUID>) -> Bool {
        !running.isEmpty && UserDefaults.app.bool(forKey: Settings.keepAwake)
    }
}
