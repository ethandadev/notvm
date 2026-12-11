import Foundation

/// A virtual machine as the app remembers it.
struct Machine: Identifiable, Codable, Equatable {
    enum System: String, Codable, CaseIterable, Identifiable {
        case windows = "Windows"
        case linux = "Linux"
        var id: String { rawValue }
    }

    var id = UUID()
    var name: String
    var system: System
    var disk: String
    var cpus = 6
    var memoryGB = 8
    var width = 1920
    var height = 1200
    var sound = true
    var graphics = true
    var acceleration = false

    /// The command line of `notvm` for this machine.
    func arguments(firmware: String) -> [String] {
        var args = [
            "--firmware", firmware, "--disk", disk, "--cpus", String(cpus), "--mem", String(memoryGB * 1024),
            "--screen", "\(width)x\(height)", "--window",
        ]
        switch system {
        case .windows:
            // Windows on arm64 has a driver for the USB adapter and none for the Intel card.
            args += ["--secure-boot", "--nic", "usb"]
        case .linux:
            if graphics { args.append("--gpu") }
        }
        if !sound { args.append("--no-audio") }
        return args
    }
}

/// Screen sizes offered, the common ones of laptops and monitors.
struct ScreenSize: Hashable, Identifiable {
    let width: Int
    let height: Int
    var id: String { "\(width)x\(height)" }
    var label: String { "\(width) × \(height)" }

    static let all = [
        ScreenSize(width: 1280, height: 800), ScreenSize(width: 1920, height: 1200),
        ScreenSize(width: 2560, height: 1440), ScreenSize(width: 2560, height: 1600),
        ScreenSize(width: 3024, height: 1890),
    ]
}
