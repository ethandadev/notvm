import Foundation
import Testing

@testable import Notvm

// The fixtures are made by hand after UTM's sources, QEMU's description of the Parallels format and the XML
// Parallels writes. No export of a real program was at hand.

private func put(_ data: inout Data, _ at: Int, _ value: UInt64, _ bytes: Int) {
    for i in 0..<bytes { data[at + i] = UInt8(truncatingIfNeeded: value >> (8 * i)) }
}

private func put(_ data: inout Data, _ at: Int, _ bytes: [UInt8]) {
    data.replaceSubrange(at..<at + bytes.count, with: bytes)
}

/// A disk of 64 sectors: a GPT, and on its EFI system partition a FAT16 with \EFI\<folder>\<name> for `processor`.
private func efiDisk(processor: UInt16, folder: String = "BOOT") -> Data {
    var disk = Data(count: 64 * 512)
    put(&disk, 510, 0xaa55, 2)
    put(&disk, 512, [UInt8]("EFI PART".utf8))
    put(&disk, 512 + 72, 2, 8)
    put(&disk, 512 + 80, 4, 4)
    put(&disk, 512 + 84, 128, 4)
    put(&disk, 1024, [0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b])
    put(&disk, 1024 + 32, 8, 8)
    let boot = 8 * 512
    put(&disk, boot + 11, 512, 2)
    disk[boot + 13] = 1
    put(&disk, boot + 14, 1, 2)
    disk[boot + 16] = 1
    put(&disk, boot + 17, 16, 2)
    put(&disk, boot + 22, 1, 2)
    // Clusters 2 (EFI), 3 (the folder) and 4 (the program), each a chain of one.
    let table = 9 * 512
    for cluster in 2...4 { put(&disk, table + cluster * 2, 0xffff, 2) }
    let root = 10 * 512
    let data = 11 * 512
    func entry(_ at: Int, _ name: String, _ ending: String, folder: Bool, cluster: UInt64) {
        let short = name.padding(toLength: 8, withPad: " ", startingAt: 0)
            + ending.padding(toLength: 3, withPad: " ", startingAt: 0)
        put(&disk, at, [UInt8](short.utf8))
        disk[at + 11] = folder ? 0x10 : 0x20
        put(&disk, at + 26, cluster, 2)
        put(&disk, at + 28, 512, 4)
    }
    entry(root, "EFI", "", folder: true, cluster: 2)
    if folder.count > 8 {
        // A long name: its part comes first, then the short name.
        let units = Array(folder.utf16) + [0]
        for (index, at) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].enumerated() {
            put(&disk, data + at, index < units.count ? UInt64(units[index]) : 0xffff, 2)
        }
        disk[data] = 0x41
        disk[data + 11] = 0x0f
        entry(data + 32, String(folder.uppercased().prefix(6)) + "~1", "", folder: true, cluster: 3)
    } else {
        entry(data, folder.uppercased(), "", folder: true, cluster: 3)
    }
    entry(data + 512, "BOOT", "EFI", folder: false, cluster: 4)
    let program = data + 1024
    put(&disk, program, [UInt8]("MZ".utf8))
    put(&disk, program + 0x3c, 0x80, 4)
    put(&disk, program + 0x80, 0x4550, 4)
    put(&disk, program + 0x84, UInt64(processor), 2)
    return disk
}

/// An expanding image of clusters of 8 sectors holding `disk`, but only the clusters that are not zeros.
private func expanding(_ disk: Data, clusters only: Set<Int>? = nil) -> Data {
    let cluster = 4096
    let count = disk.count / cluster
    var image = Data(count: cluster)
    put(&image, 0, [UInt8]("WithouFreSpacExt".utf8))
    put(&image, 16, 2, 4)
    put(&image, 28, 8, 4)
    put(&image, 32, UInt64(count), 4)
    put(&image, 36, UInt64(disk.count / 512), 8)
    put(&image, 44, 0x312e_3276, 4)
    put(&image, 48, 8, 4)
    var next = 1
    for index in 0..<count {
        let piece = disk.subdata(in: index * cluster..<(index + 1) * cluster)
        guard only?.contains(index) ?? piece.contains(where: { $0 != 0 }) else { continue }
        put(&image, 64 + index * 4, UInt64(next), 4)
        image.append(piece)
        next += 1
    }
    return image
}

@MainActor private func parallels(
    _ keep: Keep, _ name: String = "Ubuntu", layers: [Data], type: String = "Compressed", adapter: Int? = 1
) throws -> URL {
    let bundle = keep.folder.appendingPathComponent("\(name).pvm")
    let hdd = bundle.appendingPathComponent("disk.hdd")
    try FileManager.default.createDirectory(at: hdd, withIntermediateDirectories: true)
    var images = "", shots = ""
    for (index, layer) in layers.enumerated() {
        try layer.write(to: hdd.appendingPathComponent("\(index).hds"))
        images += "<Image><GUID>{\(index + 1)}</GUID><Type>\(type)</Type><File>\(index).hds</File></Image>"
        let parent = index == 0 ? "{00000000-0000-0000-0000-000000000000}" : "{\(index)}"
        shots += "<Shot><GUID>{\(index + 1)}</GUID><ParentGUID>\(parent)</ParentGUID></Shot>"
    }
    try Data("""
        <Parallels_disk_image Version="1.0"><Disk_Parameters><Disk_size>64</Disk_size></Disk_Parameters>
        <StorageData><Storage><Start>0</Start><End>64</End><Blocksize>8</Blocksize>\(images)</Storage></StorageData>
        <Snapshots>\(shots)</Snapshots></Parallels_disk_image>
        """.utf8).write(to: hdd.appendingPathComponent("DiskDescriptor.xml"))
    let network = adapter.map {
        "<NetworkAdapter id=\"0\"><Enabled>1</Enabled><EmulatedType>\($0)</EmulatedType></NetworkAdapter>"
    } ?? ""
    try Data("""
        <?xml version="1.0" encoding="UTF-8"?>
        <ParallelsVirtualMachine><Identification><VmName>\(name) box</VmName></Identification>
        <Hardware><Cpu><Number>2</Number></Cpu><Memory><RAM>3000</RAM></Memory>
        <Hdd id="0"><Enabled>1</Enabled><SystemName>/Users/someone/elsewhere/disk.hdd</SystemName></Hdd>
        \(network)</Hardware></ParallelsVirtualMachine>
        """.utf8).write(to: bundle.appendingPathComponent("config.pvs"))
    return bundle
}

@MainActor private func utm(
    _ keep: Keep, _ name: String, _ config: [String: Any], files: [String: Data] = ["disk.qcow2": Data("disk".utf8)]
) throws -> URL {
    let bundle = keep.folder.appendingPathComponent("\(name).utm")
    let data = bundle.appendingPathComponent("Data")
    try FileManager.default.createDirectory(at: data, withIntermediateDirectories: true)
    for (file, holds) in files { try holds.write(to: data.appendingPathComponent(file)) }
    try PropertyListSerialization.data(fromPropertyList: config, format: .xml, options: 0)
        .write(to: bundle.appendingPathComponent("config.plist"))
    return bundle
}

private func qemu(architecture: String = "aarch64", mode: String? = "Shared", image: String = "disk.qcow2") -> [String: Any] {
    [
        "Backend": "QEMU", "ConfigurationVersion": 4, "Information": ["Name": "Debian"],
        "System": ["Architecture": architecture, "Target": "virt", "CPUCount": 4, "MemorySize": 4096],
        "QEMU": ["UEFIBoot": true],
        "Drive": [
            ["ImageType": "CD", "Interface": "USB"],
            ["ImageName": image, "ImageType": "Disk", "Interface": "VirtIO"],
        ],
        "Network": mode.map { [["Mode": $0]] } ?? [],
    ]
}

@MainActor @Test func aQEMUMachineOfUTMsIsRead() throws {
    let keep = try Keep("utm-qemu")
    let read = try ForeignBundle.read(try utm(keep, "a", qemu(mode: "Host")))
    #expect(read.name == "Debian" && read.system == .linux)
    #expect(read.cpus == 4 && read.memoryMB == 4096)
    #expect(read.network == .hostOnly)
    #expect(read.disks.count == 1 && read.variables == nil)
    #expect(try ForeignBundle.read(try utm(keep, "b", qemu(mode: nil))).network == .none)
    let bridged = try ForeignBundle.read(try utm(keep, "c", qemu(mode: "Bridged")))
    #expect(bridged.left == [.bridged])
}

@MainActor @Test func appleMachinesOfUTMsAreRead() throws {
    let keep = try Keep("utm-apple")
    let linux: [String: Any] = [
        "Backend": "Apple", "ConfigurationVersion": 4, "Information": ["Name": "Fedora"],
        "System": [
            "CPUCount": 0, "MemorySize": 8192,
            "Boot": ["OperatingSystem": "Linux", "UEFIBoot": true, "EfiVariableStoragePath": "efi_vars.fd"],
        ],
        "Drive": [["ImageName": "root.img"]], "Network": [["Mode": "Shared"]],
    ]
    let read = try ForeignBundle.read(try utm(keep, "l", linux, files: ["root.img": Data("disk".utf8)]))
    #expect(read.system == .linux && read.cpus == nil && read.left == [.firmware])

    var mac = linux
    mac["Information"] = ["Name": "Sequoia"]
    mac["System"] = [
        "CPUCount": 4, "MemorySize": 8192, "Boot": ["OperatingSystem": "macOS"],
        "MacPlatform": [
            "HardwareModel": Data("model".utf8), "MachineIdentifier": Data("id".utf8),
            "AuxiliaryStoragePath": "aux",
        ],
    ]
    let files = ["root.img": Data("disk".utf8), "aux": Data("aux".utf8)]
    let readMac = try ForeignBundle.read(try utm(keep, "m", mac, files: files))
    #expect(readMac.system == .macos && readMac.mac?.hardwareModel == Data("model".utf8))

    mac["Drive"] = [["ImageName": "root.img"], ["ImageName": "data.img"]]
    let two = files.merging(["data.img": Data("more".utf8)]) { first, _ in first }
    let readTwo = try ForeignBundle.read(try utm(keep, "n", mac, files: two))
    #expect(readTwo.disks.count == 1 && readTwo.left == [.disks(1, taken: 1)])
}

@MainActor @Test func machinesForIntelAreRefused() throws {
    let keep = try Keep("utm-intel")
    #expect(throws: ForeignBundle.Refusal.intel("Debian")) {
        try ForeignBundle.read(try utm(keep, "a", qemu(architecture: "x86_64")))
    }
    #expect(throws: ForeignBundle.Refusal.processor("Debian")) {
        try ForeignBundle.read(try utm(keep, "b", qemu(architecture: "riscv64")))
    }
    #expect(throws: ForeignBundle.Refusal.intel("Old box")) {
        try ForeignBundle.read(try parallels(keep, "Old", layers: [expanding(efiDisk(processor: 0x8664))]))
    }
}

@MainActor @Test func aNameOrALinkThatLeadsOutOfABundleIsNotFollowed() throws {
    let keep = try Keep("utm-escape")
    try keep.file("secret.img")
    #expect(throws: ForeignBundle.Refusal.unreadable("../../secret.img")) {
        try ForeignBundle.read(try utm(keep, "a", qemu(image: "../../secret.img")))
    }
    let bundle = try utm(keep, "b", qemu(image: "link.img"))
    try FileManager.default.createSymbolicLink(
        at: bundle.appendingPathComponent("Data/link.img"),
        withDestinationURL: keep.folder.appendingPathComponent("secret.img"))
    #expect(throws: ForeignBundle.Refusal.unreadable("link.img")) { try ForeignBundle.read(bundle) }
}

@MainActor @Test func stateLyingBesideADiskOfUTMsIsRefused() throws {
    let keep = try Keep("utm-state")
    try keep.file("secret")
    let linked = try utm(keep, "a", qemu(image: "disk.img"), files: ["disk.img": Data("disk".utf8)])
    try FileManager.default.createSymbolicLink(
        at: linked.appendingPathComponent("Data/disk.img.nvram"),
        withDestinationURL: keep.folder.appendingPathComponent("secret"))
    #expect(throws: ForeignBundle.Refusal.unreadable("disk.img")) { try ForeignBundle.read(linked) }
    let files = ["disk.img": Data("disk".utf8), "disk.img.identity": Data("planted".utf8)]
    let planted = try utm(keep, "b", qemu(image: "disk.img"), files: files)
    #expect(throws: ForeignBundle.Refusal.unreadable("disk.img")) { try ForeignBundle.read(planted) }
}

@MainActor @Test func aParallelsMachineIsReadWithItsSnapshotsOnTop() throws {
    let keep = try Keep("pvm")
    var disk = efiDisk(processor: 0xaa64)
    put(&disk, 40 * 512, [UInt8]("old".utf8))
    var changed = disk
    put(&changed, 40 * 512, [UInt8]("new".utf8))
    let bundle = try parallels(keep, layers: [expanding(disk), expanding(changed, clusters: [5])], adapter: 0)
    let read = try ForeignBundle.read(bundle)
    #expect(read.name == "Ubuntu box" && read.system == .linux)
    #expect(read.cpus == 2 && read.memoryMB == 3000 && read.network == .hostOnly)
    #expect(read.left == [.firmware])
    guard case .parallels(let parallelsDisk) = read.disks.first else {
        Issue.record("no disk")
        return
    }
    #expect(parallelsDisk.size == 64 * 512)
    let out = keep.folder.appendingPathComponent("out.img")
    try parallelsDisk.write(to: out)
    #expect(try Data(contentsOf: out) == changed)
}

@MainActor @Test func windowsIsToldFromTheDiskAndAPlainOrBIOSDiskFromItsStart() throws {
    let keep = try Keep("pvm-kinds")
    let windows = try parallels(keep, "W", layers: [efiDisk(processor: 0xaa64, folder: "Microsoft")], type: "Plain")
    #expect(try ForeignBundle.read(windows).system == .windows)
    var bios = Data(count: 64 * 512)
    put(&bios, 0, [0xeb, 0x63])
    put(&bios, 510, 0xaa55, 2)
    let old = try parallels(keep, "B", layers: [bios], type: "Plain")
    #expect(throws: ForeignBundle.Refusal.bios("B box")) { try ForeignBundle.read(old) }
}

@Test(.timeLimit(.minutes(1))) func foldersThatLoopAreReadOnce() throws {
    var disk = efiDisk(processor: 0xaa64)
    // \EFI is a chain that comes back to itself, full of folders that are \EFI again.
    put(&disk, 9 * 512 + 2 * 2, 2, 2)
    for at in stride(from: 11 * 512, to: 12 * 512, by: 32) {
        put(&disk, at, [UInt8]("LOOP       ".utf8))
        disk[at + 11] = 0x10
        put(&disk, at + 26, 2, 2)
    }
    var reads = 0
    let probe = try DiskProbe.read { at, count in
        reads += 1
        var data = Data(disk.dropFirst(Int(at)).prefix(count))
        data.count = count
        return data
    }
    #expect(probe == .unknown(windows: false))
    #expect(reads < 1000)
}

@MainActor @Test func aParallelsDiskInUseIsRefused() throws {
    let keep = try Keep("pvm-running")
    var image = expanding(efiDisk(processor: 0xaa64))
    put(&image, 44, 0x746f_6e59, 4)
    let bundle = try parallels(keep, layers: [image])
    #expect(throws: ForeignBundle.Refusal.running("Ubuntu box")) { try ForeignBundle.read(bundle) }
}

@MainActor @Test func aParallelsMachineIsImportedAndTheOriginalLeftAlone() async throws {
    let keep = try Keep("pvm-import")
    let disk = efiDisk(processor: 0xaa64)
    let bundle = try parallels(keep, layers: [expanding(disk)], adapter: nil)
    let before = try Data(contentsOf: bundle.appendingPathComponent("disk.hdd/0.hds"))
    let id = try #require(await keep.library.importBundle(bundle))
    let machine = try #require(keep.library.machines.first { $0.id == id })
    #expect(machine.name == "Ubuntu box" && machine.offline == true && machine.cpus == 2)
    #expect(machine.memoryGB == min(3, max(Machine.mostMemoryGB, 2)))
    #expect(machine.diskBytes == UInt64(disk.count))
    #expect(try Data(contentsOf: URL(fileURLWithPath: machine.disk)) == disk)
    #expect(try Data(contentsOf: bundle.appendingPathComponent("disk.hdd/0.hds")) == before)
}

@MainActor @Test func aRefusedMachineLeavesNothingBehind() async throws {
    let keep = try Keep("pvm-refused")
    let bundle = try parallels(keep, layers: [expanding(efiDisk(processor: 0x8664))])
    #expect(await keep.library.importBundle(bundle) == nil)
    #expect(keep.library.problem == "“Ubuntu box” is a machine for Intel PCs, which notvm cannot run yet.")
    #expect(try FileManager.default.contentsOfDirectory(atPath: keep.disks.path).isEmpty)
}

/// A variable as an authenticated EDK2 store holds it.
private func variable(_ name: String, guid: [UInt8], data: [UInt8], state: UInt8 = 0x3f) -> [UInt8] {
    var units = name.utf16.flatMap { [UInt8($0 & 0xff), UInt8($0 >> 8)] }
    units += [0, 0]
    var head = Data(count: 60)
    put(&head, 0, 0x55aa, 2)
    head[2] = state
    put(&head, 4, 7, 4)
    put(&head, 36, UInt64(units.count), 4)
    put(&head, 40, UInt64(data.count), 4)
    put(&head, 44, guid)
    var all = [UInt8](head) + units + data
    while all.count % 4 != 0 { all.append(0xff) }
    return all
}

@MainActor @Test func onlyBootEntriesAndShimsKeysGoOver() throws {
    let global: [UInt8] = [
        0x61, 0xdf, 0xe4, 0x8b, 0xca, 0x93, 0xd2, 0x11, 0xaa, 0x0d, 0x00, 0xe0, 0x98, 0x03, 0x2b, 0x8c,
    ]
    var source = ForeignVariables.header
    source += variable("BootOrder", guid: global, data: [1, 0])
    source += variable("PK", guid: global, data: [9])
    source += variable("Boot0001", guid: global, data: [5, 5], state: 0x3d)
    source += variable("Boot0001", guid: global, data: [7])
    source += [UInt8](repeating: 0xff, count: 512)
    let flash = try #require(ForeignVariables.carried(from: Data(source)))
    #expect(flash.count == 1 << 20)
    #expect([UInt8](flash.prefix(0x64)) == ForeignVariables.header)
    let kept = variable("BootOrder", guid: global, data: [1, 0]) + variable("Boot0001", guid: global, data: [7])
    #expect([UInt8](flash[0x64..<0x64 + kept.count]) == kept)
    #expect(flash[0x64 + kept.count] == 0xff)
    #expect(ForeignVariables.carried(from: Data(repeating: 0xff, count: 4096)) == nil)
}

@MainActor @Test func theInformationListOpensBothKindsOfBundle() throws {
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().appendingPathComponent("Info.plist")
    let info = try #require(PropertyListSerialization.propertyList(from: Data(contentsOf: file), format: nil)
        as? [String: Any])
    let documents = try #require(info["CFBundleDocumentTypes"] as? [[String: Any]])
    #expect(documents.contains { $0["CFBundleTypeExtensions"] as? [String] == ["utm", "pvm"] })
}
