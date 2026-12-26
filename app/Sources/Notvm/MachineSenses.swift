import Foundation
import IOKit

/// The Mac's ambient light sensor, read as `notvm` reads it: the `CurrentLux` property its driver keeps in the I/O
/// registry, through IOKit's public calls. The property is not documented, so a Mac or a macOS without it has none.
enum HostLight {
    static let readable: Bool = {
        let matching = IOServiceMatching("IOService") as NSMutableDictionary
        matching["IOPropertyExistsMatch"] = "CurrentLux"
        let service = IOServiceGetMatchingService(kIOMainPortDefault, matching)
        guard service != 0 else { return false }
        defer { IOObjectRelease(service) }
        let value = IORegistryEntryCreateCFProperty(service, "CurrentLux" as CFString, kCFAllocatorDefault, 0)
        return value?.takeRetainedValue() is NSNumber
    }()
}

extension Machine {
    /// The sensor is a USB device that says it is virtual, which a hidden machine therefore cannot have.
    var canHaveLightSensor: Bool { system != .macos && hasUSB && !hidden }

    /// Whether the machine's hardware is new enough for the sensor, revision 5, going by what `notvm` keeps beside its
    /// disk. A disk with no such file is new, and gets the newest, unless something has run on it.
    var hasHardwareForLightSensor: Bool {
        guard let text = try? String(contentsOfFile: disk + ".identity", encoding: .utf8) else {
            return !["nvram", "tpm", "suspend", "snapshots"].contains {
                FileManager.default.fileExists(atPath: "\(disk).\($0)")
            }
        }
        let lines = text.split(separator: "\n").dropFirst().map { $0.trimmingCharacters(in: .whitespaces) }
        let revision = lines.lazy.compactMap { line -> Int? in
            let words = line.split(separator: " ")
            return words.count == 2 && words[0] == "hardware" ? Int(words[1]) : nil
        }.first
        return lines.contains("default") && (revision ?? 1) >= 5
    }

    /// What `notvm` is told about the light sensor and the fan's noise.
    var senseOptions: [String] {
        guard system != .macos else { return [] }
        var options: [String] = []
        if lightSensor == true, canHaveLightSensor { options.append("--light-sensor") }
        if fanNoise == true { options.append("--fan-noise") }
        return options
    }
}
