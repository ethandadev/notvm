import Foundation

/// The file the setup screen of a machine keeps beside its disk (`<disk>.setup`, see `setup.rs` in notvm-cli), as much
/// of it as an import takes from an archive, which is not to be trusted.
enum SetupChoices {
    /// The text to keep for the file at `url`, or nil when there is nothing in it that can be kept.
    static func cleaned(at url: URL) -> String? {
        // What the screen writes is a few hundred bytes.
        guard let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize, size <= 4096,
              let text = try? String(contentsOf: url, encoding: .utf8) else { return nil }
        return cleaned(text, cores: ProcessInfo.processInfo.processorCount,
                       memoryMB: max(Machine.mostMemoryGB, 2) * 1024)
    }

    /// Every line written again from what was understood of it, with processors and memory cut to what this Mac has.
    /// One line that is not understood and nothing is kept, which is what notvm does with such a file too.
    static func cleaned(_ text: String, cores: Int, memoryMB: Int) -> String? {
        var kept: [String: String] = [:]
        for line in text.split(whereSeparator: \.isNewline) {
            let line = String(line.prefix { $0 != "#" }).trimmingCharacters(in: .whitespaces)
            if line.isEmpty { continue }
            guard let equals = line.firstIndex(of: "=") else { return nil }
            let name = line[..<equals].trimmingCharacters(in: .whitespaces)
            let value = line[line.index(after: equals)...].trimmingCharacters(in: .whitespaces)
            let word = value.count > 1 && value.hasPrefix("\"") && value.hasSuffix("\"")
                ? String(value.dropFirst().dropLast()) : value
            switch name {
            case "cpus":
                guard let number = UInt32(word), number > 0 else { return nil }
                kept[name] = String(min(Int(number), cores))
            case "mem":
                guard let number = UInt32(word), number > 0 else { return nil }
                kept[name] = String(min(max(Int(number), 512), memoryMB))
            case "setup-delay":
                guard let number = UInt32(word) else { return nil }
                kept[name] = String(min(number, 30))
            case "secure-boot", "tpm", "usb-display":
                guard value == "true" || value == "false" else { return nil }
                kept[name] = value
            case "nic":
                guard ["intel", "usb", "virtio", "none"].contains(word) else { return nil }
                // These settings come after the app's, so a card named here would undo Offline. Only having none is kept.
                if word == "none" { kept[name] = "\"none\"" }
            case "boot-once":
                guard devices.contains(word) else { return nil }
                kept[name] = "\"\(word)\""
            case "boot-order":
                guard value.hasPrefix("["), value.hasSuffix("]") else { return nil }
                let order = value.dropFirst().dropLast().split(separator: ",")
                    .map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
                guard order.allSatisfy({ entry in devices.contains { entry == "\"\($0)\"" } }),
                      Set(order).count == order.count else { return nil }
                kept[name] = "[\(order.joined(separator: ", "))]"
            default:
                return nil
            }
        }
        guard !kept.isEmpty else { return nil }
        return kept.sorted { $0.key < $1.key }.map { "\($0.key) = \($0.value)\n" }.joined()
    }

    private static let devices = ["disk", "usb", "net"]
}
