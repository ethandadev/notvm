import Foundation
import UniformTypeIdentifiers

/// A machine as UTM or Parallels keeps it: a folder ("bundle") that holds its settings and disks. Only ever read.
///
/// The readers follow UTM's own sources (`Configuration/UTM*Configuration*.swift`), QEMU's description of the
/// Parallels disk format (`docs/interop/parallels.rst`) and the XML that Parallels' `config.pvs` and
/// `DiskDescriptor.xml` are written in. None has been tried on a real export: see `docs/importing.md`.
///
/// A bundle comes from anywhere, so no name in it may lead out of it, and no link in it is followed.
struct ForeignBundle: Equatable, Sendable {
    static let endings: Set<String> = ["utm", "pvm"]

    static func looks(like url: URL) -> Bool { url.isFileURL && endings.contains(url.pathExtension.lowercased()) }

    /// What a file window may pick besides files: whatever the Mac takes these two to be.
    static var contentTypes: [UTType] {
        endings.sorted().compactMap { UTType(filenameExtension: $0, conformingTo: .package) }
    }

    enum Net: Equatable, Sendable {
        case usual, hostOnly, bridged, none
    }

    enum Disk: Equatable, Sendable {
        /// A raw, qcow2 or VMDK file, which `notvm img import` reads.
        case image(URL)
        case parallels(ParallelsDisk)
    }

    /// The files a macOS machine of UTM's is made of, beside its disk.
    struct Mac: Equatable, Sendable {
        var auxiliary: URL
        var hardwareModel: Data
        var identifier: Data
    }

    /// What is left behind, each said in the new machine's notes.
    enum Left: Equatable, Sendable {
        case disks(Int, taken: Int), bridged, firmware, savedState
    }

    var name: String
    var system: Machine.System
    var cpus: Int?
    var memoryMB: Int?
    var network = Net.usual
    var disks: [Disk] = []
    /// The UEFI variables of a QEMU machine of UTM's.
    var variables: URL?
    var mac: Mac?
    var left: [Left] = []

    enum Refusal: Error, Equatable {
        case intel(String)
        case processor(String)
        case bios(String)
        case running(String)
        case encrypted(String)
        case unreadable(String)
        case noDisk(String)

        var message: String {
            switch self {
            case .intel(let name):
                String(localized: "“\(name)” is a machine for Intel PCs, which notvm cannot run yet.")
            case .processor(let name):
                String(localized: "“\(name)” is for a processor that notvm does not run: only ARM64 machines can be brought over.")
            case .bios(let name):
                String(localized: "“\(name)” does not start through UEFI, which notvm needs.")
            case .running(let name):
                String(localized: "“\(name)” was not shut down. Shut it down in the program it belongs to, then try again.")
            case .encrypted(let name):
                String(localized: "“\(name)” has an encrypted disk. Turn the encryption off in the program it belongs to, then try again.")
            case .unreadable(let file):
                String(localized: "notvm cannot read \(file). It may be damaged, or made by a newer version of its program.")
            case .noDisk(let name):
                String(localized: "“\(name)” has no disk that notvm can read.")
            }
        }
    }

    static func read(_ bundle: URL) throws -> ForeignBundle {
        guard isFolder(bundle) else { throw Refusal.unreadable(bundle.lastPathComponent) }
        return try bundle.pathExtension.lowercased() == "utm" ? utm(bundle) : parallels(bundle)
    }

    // MARK: Files of a bundle

    /// `name` in `folder`, if it is a bare name of a plain file or folder that is there: never a way elsewhere.
    static func inside(_ folder: URL, _ name: String, folder wantsFolder: Bool = false) -> URL? {
        guard !name.isEmpty, name != ".", name != "..", !name.contains("/"), !name.contains("\0") else { return nil }
        let url = folder.appendingPathComponent(name)
        var found = stat()
        guard lstat(url.path, &found) == 0, found.st_mode & S_IFMT == (wantsFolder ? S_IFDIR : S_IFREG) else {
            return nil
        }
        return url
    }

    /// Whether anything, a link included, lies beside `disk` under a name `notvm img import` takes along as the
    /// machine's own state, following links as it does. UTM writes no such file.
    private static func hasState(beside disk: URL) -> Bool {
        ["nvram", "tpm", "identity", "fingerprint"].contains {
            Library.exists(URL(fileURLWithPath: disk.path + "." + $0))
        }
    }

    private static func isFolder(_ url: URL) -> Bool {
        var found = stat()
        return stat(url.path, &found) == 0 && found.st_mode & S_IFMT == S_IFDIR
    }

    /// A settings file of a sensible size.
    private static func settings(_ folder: URL, _ name: String) throws -> Data {
        guard let url = inside(folder, name),
              let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= 16 << 20,
              let data = try? Data(contentsOf: url) else { throw Refusal.unreadable(name) }
        return data
    }

    private static func shown(_ name: String?, else other: URL) -> String {
        let name = name?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return name.isEmpty ? other.deletingPathExtension().lastPathComponent : name
    }

    // MARK: UTM

    private static func utm(_ bundle: URL) throws -> ForeignBundle {
        let data = try settings(bundle, "config.plist")
        guard let config = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              let backend = config["Backend"] as? String, ["QEMU", "Apple"].contains(backend),
              (config["ConfigurationVersion"] as? Int ?? 0) >= 4,
              let system = config["System"] as? [String: Any] else {
            throw Refusal.unreadable("config.plist")
        }
        let information = config["Information"] as? [String: Any]
        let name = shown(information?["Name"] as? String, else: bundle)
        let apple = backend == "Apple"
        let boot = system["Boot"] as? [String: Any]
        let guest = boot?["OperatingSystem"] as? String
        let architecture = system["Architecture"] as? String
        if let architecture, architecture != "aarch64", architecture != "arm64" {
            throw ["x86_64", "i386"].contains(architecture) ? Refusal.intel(name) : Refusal.processor(name)
        }
        // Apple's machines are for this Mac's own processor and name no other.
        guard apple || architecture != nil else { throw Refusal.unreadable("config.plist") }

        let qemu = config["QEMU"] as? [String: Any]
        let icon = (information?["Icon"] as? String ?? "").lowercased()
        var kind = Machine.System.guess(from: name)
        if kind == .macos { kind = .linux }
        if icon.hasPrefix("windows") || qemu?["TPMDevice"] as? Bool == true || qemu?["RTCLocalTime"] as? Bool == true {
            kind = .windows
        }
        if apple { kind = guest == "macOS" ? .macos : .linux }
        var machine = ForeignBundle(name: name, system: kind)
        machine.cpus = (system["CPUCount"] as? Int).flatMap { $0 > 0 ? $0 : nil }
        machine.memoryMB = (system["MemorySize"] as? Int).flatMap { $0 > 0 ? $0 : nil }

        // Apple's Linux machines can be started from a kernel file instead, which notvm's app has no place for.
        if apple, kind != .macos, boot?["UEFIBoot"] as? Bool == false { throw Refusal.bios(name) }
        if !apple, qemu?["UEFIBoot"] as? Bool == false { throw Refusal.bios(name) }

        let networks = config["Network"] as? [[String: Any]] ?? []
        switch networks.first?["Mode"] as? String {
        case nil: machine.network = .none
        case "Host": machine.network = .hostOnly
        case "Bridged":
            machine.network = .bridged
            machine.left.append(.bridged)
        default: machine.network = .usual
        }

        guard let folder = inside(bundle, "Data", folder: true) else { throw Refusal.noDisk(name) }
        var disks: [Disk] = []
        for drive in config["Drive"] as? [[String: Any]] ?? [] {
            // A removable drive names no file, and a CD is not a disk of the machine's.
            guard let file = drive["ImageName"] as? String else { continue }
            if let type = drive["ImageType"] as? String, type != "Disk" { continue }
            if !apple, drive["ImageType"] == nil { continue }
            guard let url = inside(folder, file), !hasState(beside: url) else { throw Refusal.unreadable(file) }
            if url.pathExtension.lowercased() == "iso" { continue }
            disks.append(.image(url))
        }
        guard !disks.isEmpty else { throw Refusal.noDisk(name) }
        // A macOS machine is started with one disk.
        let most = kind == .macos ? 1 : 2
        if disks.count > most { machine.left.append(.disks(disks.count - most, taken: most)) }
        machine.disks = Array(disks.prefix(most))

        if apple, kind == .macos {
            let platform = system["MacPlatform"] as? [String: Any]
            guard let model = platform?["HardwareModel"] as? Data,
                  let identifier = platform?["MachineIdentifier"] as? Data,
                  let auxiliary = inside(folder, platform?["AuxiliaryStoragePath"] as? String ?? "") else {
                throw Refusal.unreadable("config.plist")
            }
            machine.mac = Mac(auxiliary: auxiliary, hardwareModel: model, identifier: identifier)
        } else if apple {
            // Apple's own variable store, whose format is not told.
            if boot?["EfiVariableStoragePath"] != nil { machine.left.append(.firmware) }
        } else {
            let variables = inside(folder, "efi_vars.fd")
            if let variables, hasState(beside: variables) { throw Refusal.unreadable(variables.lastPathComponent) }
            machine.variables = variables
        }
        return machine
    }

    // MARK: Parallels

    private static func parallels(_ bundle: URL) throws -> ForeignBundle {
        let data = try settings(bundle, "config.pvs")
        guard let document = try? XMLDocument(data: data, options: [.nodeLoadExternalEntitiesNever]),
              let root = document.rootElement(), root.name == "ParallelsVirtualMachine",
              let hardware = root.first("Hardware") else { throw Refusal.unreadable("config.pvs") }
        let name = shown(root.first("Identification")?.text("VmName"), else: bundle)
        var kind = Machine.System.guess(from: name)
        if kind == .macos { kind = .linux }
        var machine = ForeignBundle(name: name, system: kind)
        machine.cpus = hardware.first("Cpu")?.number("Number")
        machine.memoryMB = hardware.first("Memory")?.number("RAM")

        // PRL_NET_ADAPTER_EMULATED_TYPE: 0 host-only, 1 shared, 2 bridged.
        let adapter = hardware.elements(forName: "NetworkAdapter").first { $0.number("Enabled") != 0 }
        switch adapter.map({ $0.number("EmulatedType") }) {
        case nil: machine.network = .none
        case 0: machine.network = .hostOnly
        case 2:
            machine.network = .bridged
            machine.left.append(.bridged)
        default: machine.network = .usual
        }

        var disks: [ParallelsDisk] = []
        for drive in hardware.elements(forName: "Hdd") where drive.number("Enabled") != 0 {
            // The path may be written from the root of the Mac it was made on: only the name in the bundle counts.
            let path = drive.text("SystemName") ?? ""
            let file = (path as NSString).lastPathComponent
            guard let folder = inside(bundle, file, folder: true) else { throw Refusal.unreadable(file) }
            disks.append(try ParallelsDisk.read(folder, of: name))
        }
        guard let first = disks.first else { throw Refusal.noDisk(name) }
        if disks.count > 2 { machine.left.append(.disks(disks.count - 2, taken: 2)) }
        machine.disks = disks.prefix(2).map(Disk.parallels)

        // Parallels does not say what processor a machine is for in a way that is documented, so the disk is asked.
        switch try DiskProbe.read(first) {
        case .intel: throw Refusal.intel(name)
        case .bios: throw Refusal.bios(name)
        case .arm(let windows), .unknown(let windows):
            if windows { machine.system = .windows }
        }
        // Parallels keeps its firmware's variables in a format of its own.
        machine.left.append(.firmware)
        let files = (try? FileManager.default.contentsOfDirectory(atPath: bundle.path)) ?? []
        if files.contains(where: { ["mem", "sav"].contains(($0 as NSString).pathExtension.lowercased()) }) {
            machine.left.append(.savedState)
        }
        return machine
    }
}

extension XMLElement {
    fileprivate func first(_ name: String) -> XMLElement? { elements(forName: name).first }

    fileprivate func text(_ name: String) -> String? {
        first(name)?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    fileprivate func number(_ name: String) -> Int? { text(name).flatMap { Int($0) } }
}
