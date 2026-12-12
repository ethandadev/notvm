import Darwin
import Foundation

/// The names a machine goes by. Everything left out keeps notvm's own, a ThinkPad X1 Carbon.
struct Identity: Codable, Equatable {
    /// The laptop to pass for, one of `Model.all`.
    var model: String?
    // What is typed here counts over the model's.
    var maker: String?
    var product: String?
    var serial: String?
    var cpu: String?
    var memoryMaker: String?
    var disk: String?
    var diskSerial: String?
    /// The name the graphics drivers in a Linux machine report.
    var gpu: String?
    var gpuMaker: String?
}

/// A laptop whose names a machine can take. Only laptops: the machine has a battery and says it is one.
struct Model: Identifiable {
    let id: String
    /// The lines of notvm's hardware profile that make it this laptop.
    let profile: [(String, String)]

    private init(
        _ id: String, maker: String, name: String, shown: String, family: String, board: String,
        bios: (vendor: String, version: String, date: String)
    ) {
        self.id = id
        profile = [
            ("manufacturer", maker), ("product_name", name), ("product_version", shown), ("family", family),
            ("sku", name), ("board_product", board), ("bios_vendor", bios.vendor), ("bios_version", bios.version),
            ("bios_date", bios.date),
        ]
    }

    static let all = [
        Model(
            "Dell XPS 15", maker: "Dell Inc.", name: "XPS 15 9530", shown: "XPS 15 9530", family: "XPS",
            board: "0RH1JY", bios: ("Dell Inc.", "1.14.0", "07/10/2024")),
        Model(
            "HP EliteBook 840", maker: "HP", name: "HP EliteBook 840 14 inch G10 Notebook PC", shown: "SBKPF",
            family: "103C_5336AN HP EliteBook", board: "8B41", bios: ("HP", "V70 Ver. 01.07.00", "08/22/2024")),
        Model(
            "ASUS Zenbook 14", maker: "ASUSTeK COMPUTER INC.", name: "Zenbook UX3405MA_UX3405MA", shown: "1.0",
            family: "Zenbook", board: "UX3405MA",
            bios: ("American Megatrends International, LLC.", "UX3405MA.305", "05/21/2024")),
        Model(
            "Framework Laptop 13", maker: "Framework", name: "Laptop 13 (AMD Ryzen 7040Series)", shown: "A7",
            family: "13in Laptop", board: "FRANMDCP07", bios: ("INSYDE Corp.", "03.05", "03/29/2024")),
    ]
}

/// A graphics adapter's name and its maker's, as the drivers would report them.
struct GraphicsName: Identifiable, Hashable {
    let name: String
    let maker: String
    var id: String { name }

    static let thisMac: GraphicsName = {
        var size = 0
        sysctlbyname("machdep.cpu.brand_string", nil, &size, nil, 0)
        var bytes = [UInt8](repeating: 0, count: size)
        sysctlbyname("machdep.cpu.brand_string", &bytes, &size, nil, 0)
        let name = String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self)
        return GraphicsName(name: name.isEmpty ? "Apple GPU" : name, maker: "Apple")
    }()

    static let all = [
        thisMac,
        GraphicsName(name: "Intel Iris Xe Graphics", maker: "Intel"),
        GraphicsName(name: "AMD Radeon 780M", maker: "AMD"),
        GraphicsName(name: "NVIDIA GeForce RTX 4070", maker: "NVIDIA Corporation"),
    ]
}

extension Identity {
    /// Printable ASCII without what would end a quoted string, here or in a shell.
    static func clean(_ text: String?) -> String? {
        let kept = String((text ?? "").unicodeScalars.filter { (32..<127).contains($0.value) && !"\"'\\#".unicodeScalars.contains($0) })
            .trimmingCharacters(in: .whitespaces)
        return kept.isEmpty ? nil : String(kept.prefix(64))
    }

    /// The hardware profile `notvm --profile` reads, or nil when nothing about the hardware was changed. `seed` is
    /// the machine's own, so that two machines of one model differ in their serial numbers.
    func profile(seed: UUID) -> String? {
        var lines: [(String, String)] = []
        if let model = Model.all.first(where: { $0.id == self.model }) {
            let hex = seed.uuidString.replacingOccurrences(of: "-", with: "")
            let number = "PF" + hex.prefix(6)
            lines = model.profile
            lines += [("serial_number", number), ("chassis_serial", number), ("board_serial", "L1" + hex.suffix(9))]
            lines.append(("uuid", seed.uuidString))
        }
        func set(_ value: String?, _ keys: String...) {
            guard let value = Self.clean(value) else { return }
            for key in keys {
                lines.removeAll { $0.0 == key }
                lines.append((key, value))
            }
        }
        set(maker, "manufacturer")
        set(product, "product_name", "product_version", "family")
        set(serial, "serial_number", "chassis_serial")
        set(cpu, "cpu_version")
        set(memoryMaker, "dimm_manufacturer")
        set(disk, "disk_model")
        set(diskSerial, "disk_serial")
        return lines.isEmpty ? nil : lines.map { "\($0.0) = \"\($0.1)\"" }.joined(separator: "\n") + "\n"
    }

    /// The line that, run once in a Linux machine, has its graphics drivers report these names.
    var renameGraphics: String {
        let name = Self.clean(gpu) ?? GraphicsName.thisMac.name
        let maker = Self.clean(gpuMaker) ?? GraphicsName.thisMac.maker
        return "printf '%s\\n' 'force_vk_devicename=\"\(name)\"' 'force_gl_renderer=\"\(name)\"' "
            + "'force_gl_vendor=\"\(maker)\"' | sudo tee -a /etc/environment"
    }
}
