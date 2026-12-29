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

    /// What `notvm` is told about the light sensor and the fan's noise.
    var senseOptions: [String] {
        guard system != .macos else { return [] }
        var options: [String] = []
        if lightSensor == true, canHaveLightSensor { options.append("--light-sensor") }
        if fanNoise == true { options.append("--fan-noise") }
        return options
    }
}
