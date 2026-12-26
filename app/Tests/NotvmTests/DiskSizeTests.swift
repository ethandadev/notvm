import AppKit
import Testing

@testable import Notvm

/// The size of a machine's disk: what was picked, for one made now, and for every other exactly what it has always had.

/// A list as 0.9.0 wrote it: no size of the disk anywhere in it.
private let listOf090 = """
    [{"acceleration":false,"cpus":4,"disk":"/nowhere/a.img","graphics":true,"height":1200,\
    "id":"6F9619FF-8B86-4011-B42D-00C04FC964FF","identity":{"model":"Dell XPS 15"},"memoryGB":8,"name":"Debian",\
    "sound":true,"system":"Linux","width":1920}]
    """

@MainActor @Test func aMachineFrom090IsStartedExactlyAsBefore() throws {
    let keep = try Keep("size-090")
    let old = try #require(try JSONDecoder().decode([Machine].self, from: Data(listOf090.utf8)).first)
    try Data(listOf090.utf8).write(to: keep.library.folder.appendingPathComponent("machines.json"))
    let library = Library()
    let machine = try #require(library.machines.first)
    #expect(machine == old)
    #expect(machine.diskBytes == nil)
    #expect(machine.arguments(firmware: "fw", capture: "c") == [
        "--firmware", "fw", "--disk", "/nowhere/a.img", "--cpus", "4", "--mem", "8192", "--screen", "1920x1200",
        "--window", "--title", "Debian", "--no-serial-console", "--sandbox", "--gpu",
    ])
    // Byte for byte the file 0.9.0 wrote: nothing about the disk, so the engine's 500 GB.
    #expect(machine.hardwareProfile == """
        manufacturer = "Dell Inc."
        product_name = "XPS 15 9530"
        product_version = "XPS 15 9530"
        family = "XPS"
        sku = "XPS 15 9530"
        board_product = "0RH1JY"
        bios_vendor = "Dell Inc."
        bios_version = "1.14.0"
        bios_date = "07/10/2024"
        serial_number = "PF6F9619"
        chassis_serial = "PF6F9619"
        board_serial = "L104FC964FF"
        uuid = "6F9619FF-8B86-4011-B42D-00C04FC964FF"

        """)
    var renamed = machine
    renamed.name = "Other"
    library.update(renamed)
    let saved = try String(contentsOf: library.folder.appendingPathComponent("machines.json"), encoding: .utf8)
    #expect(!saved.contains("diskBytes"))
}

@MainActor private func made(_ keep: Keep, _ gigabytes: Int, _ system: Machine.System = .linux) throws -> Machine {
    let id = try #require(keep.library.create(name: "m", system: system, gigabytes: gigabytes, installer: nil, model: nil))
    return try #require(keep.library.machines.first { $0.id == id })
}

private func length(_ path: String) throws -> UInt64 {
    try #require(try FileManager.default.attributesOfItem(atPath: path)[.size] as? UInt64)
}

@MainActor @Test func aNewMachineHasTheSizeThatWasPicked() throws {
    let keep = try Keep("size-new")
    let machine = try made(keep, 64)
    #expect(machine.diskBytes == 64 << 30)
    #expect(try length(machine.disk) == 64 << 30)
    // Only the size: no drive of this line holds 64 GB, so it keeps the name it has.
    #expect(machine.hardwareProfile == "disk_bytes = 68719476736\n")
    #expect(keep.library.commandLine(machine).contains("--profile"))
    let mac = try made(keep, 64, .macos)
    #expect(mac.diskBytes == nil)
}

@MainActor @Test func aTrialAndADownloadAreMadeWithTheirSizeToo() async throws {
    let keep = try Keep("size-try")
    keep.library.launch = { _, _ in true }
    let id = try #require(await keep.library.tryOut(try keep.file("x.iso")))
    let machine = try #require(keep.library.machines.first { $0.id == id })
    #expect(machine.diskBytes == UInt64(Settings.newDisk) << 30)
}

@Test func theDriveIsNamedForItsSizeWhereSuchADriveExists() {
    let names = [(16, nil), (128, nil), (240, "250GB"), (256, "250GB"), (496, "500GB"), (512, "500GB"),
                 (768, nil), (1000, "1TB"), (1024, "1TB"), (2000, "2TB")] as [(UInt64, String?)]
    for (gigabytes, name) in names {
        #expect(Machine.driveModel(for: gigabytes << 30) == name.map { "Samsung SSD 970 EVO Plus \($0)" }, "\(gigabytes)")
    }
}

@Test func aNameTypedByHandOrALaptopsOwnLinesStay() throws {
    var machine = Machine(name: "m", system: .linux, disk: "/d.img")
    machine.diskBytes = 256 << 30
    #expect(machine.hardwareProfile?.contains("disk_model = \"Samsung SSD 970 EVO Plus 250GB\"\n") == true)
    machine.identity = Identity(model: "Surface Laptop 7")
    let lines = try #require(machine.hardwareProfile)
    #expect(lines.hasPrefix("preset = ") && lines.contains("disk_bytes = 274877906944\n"))
    machine.identity = Identity(disk: "My Drive")
    #expect(machine.hardwareProfile == "disk_model = \"My Drive\"\ndisk_bytes = 274877906944\n")
}

@Test @MainActor func aNewMachineGets500GBUnlessASizeWasChosen() throws {
    let name = "notvm-size-\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: name))
    defer { defaults.removePersistentDomain(forName: name) }
    #expect(Settings.newDisk(in: defaults) == 500)
    defaults.set(64, forKey: Settings.disk)
    #expect(Settings.newDisk(in: defaults) == 64)
}

@MainActor @Test func aDiskBroughtInIsAsLargeAsPickedOrAsItIs() async throws {
    let keep = try Keep("size-import")
    let tool = try keep.file("import", "#!/bin/sh\ncp \"$3\" \"$4\"\n")
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    keep.library.binaryOverride = tool
    let image = try keep.file("cloud.qcow2")
    for (picked, size) in [(32, 32), (nil, Settings.newDisk)] as [(Int?, Int)] {
        let id = try #require(await keep.library.importDisk(image, gigabytes: picked, model: nil))
        let machine = try #require(keep.library.machines.first { $0.id == id })
        #expect(machine.diskBytes == UInt64(size) << 30)
        #expect(try length(machine.disk) == UInt64(size) << 30)
    }
    // An image that holds more than was picked keeps all it holds, and is told no size: it may be an old disk of
    // notvm's own, whose system saw 500 GB and never wrote the end of it.
    let large = try FileHandle(forWritingTo: image)
    try large.truncate(atOffset: 40 << 30)
    try large.close()
    try Data("#!/bin/sh\ntruncate -s 40g \"$4\"\n".utf8).write(to: tool)
    let id = try #require(await keep.library.importDisk(image, gigabytes: 16, model: nil))
    let kept = try #require(keep.library.machines.first { $0.id == id })
    #expect(kept.diskBytes == nil && kept.hardwareProfile?.contains("disk_bytes") != true)
    #expect(try length(kept.disk) == 40 << 30)
}

@MainActor @Test func aDiskAddedAsItIsHasNoSizeRecorded() throws {
    let keep = try Keep("size-add")
    for name in ["a.img", "b.ndisk"] {
        let id = try #require(keep.library.add(disk: try keep.file(name)))
        #expect(keep.library.machines.first { $0.id == id }?.diskBytes == nil)
    }
}

@MainActor @Test func makingADiskBiggerChangesNeitherTheRecordNorTheName() async throws {
    let keep = try Keep("size-grow")
    let machine = try made(keep, 256)
    keep.library.grow(machine, toGigabytes: 512)
    #expect(try length(machine.disk) == 512 << 30)
    let now = try #require(keep.listed(machine))
    #expect(now.diskBytes == 256 << 30)
    #expect(now.hardwareProfile == machine.hardwareProfile)
}

@MainActor @Test func copiesRemovalsAndExportsKeepTheSize() async throws {
    let keep = try Keep("size-copies")
    let machine = try made(keep, 32)
    try keep.fakeTool()
    let twin = try #require(await keep.library.duplicate(machine))
    #expect(keep.library.machines.first { $0.id == twin }?.diskBytes == 32 << 30)

    var template = machine
    template.template = true
    keep.library.update(template)
    let fromTemplate = try #require(await keep.library.duplicate(template))
    #expect(keep.library.machines.first { $0.id == fromTemplate }?.diskBytes == 32 << 30)

    let removed = try #require(keep.library.removeKeepingDisk(twin))
    #expect(keep.library.restore(removed) == twin)
    #expect(keep.library.machines.first { $0.id == twin }?.diskBytes == 32 << 30)

    let file = keep.folder.appendingPathComponent("m.notvm")
    #expect(await keep.library.export(machine, to: file))
    let id = try #require(await keep.library.importMachine(from: file))
    let back = try #require(keep.library.machines.first { $0.id == id })
    #expect(back.diskBytes == 32 << 30)
    #expect(try length(back.disk) == 32 << 30)
}

@Test func anArchiveSaysNoMoreThanASizeThatCanBe() {
    var machine = Machine(name: "m", system: .linux, disk: "d.img")
    #expect(machine.imported().diskBytes == nil)
    for (said, kept) in [(64 << 30, 64 << 30), (0, nil), (UInt64.max, nil)] as [(UInt64, UInt64?)] {
        machine.diskBytes = said
        #expect(machine.imported().diskBytes == kept)
    }
}

/// A launch record can be older than the list: 0.9.0 drops the size, and runs the machine with 500 GB from then on.
@Test func aLaunchRecordNeverChangesTheSize() {
    var started = Machine(name: "m", system: .linux, disk: "d.img")
    started.diskBytes = 64 << 30
    var now = started
    now.diskBytes = nil
    #expect(Library.keepingLaunchedHardware(started, now: now).diskBytes == nil)
    #expect(!Library.hardwareDiffers(started, now: now))
    #expect(Library.keepingLaunchedHardware(now, now: started).diskBytes == 64 << 30)
}

/// A library with a stand-in engine, which can start a machine.
@MainActor private func startable(_ keep: Keep) throws -> Library {
    for path in ["target/release/notvm", "artifacts/notvm-efi.fd"] {
        let file = keep.folder.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("#!/bin/sh\nexit 0\n".utf8).write(to: file)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
    }
    setenv("NOTVM_LIBRARY", keep.library.folder.path, 1)
    setenv("NOTVM_ROOT", keep.folder.path, 1)
    let library = Library()
    unsetenv("NOTVM_ROOT")
    return library
}

/// What the engine is told of the disk's size when the machine is started.
@MainActor private func toldAtStart(_ library: Library, _ machine: Machine) throws -> String {
    #expect(library.start(machine))
    let profile = library.folder.appendingPathComponent("\(machine.id.uuidString).profile")
    return (try? String(contentsOf: profile, encoding: .utf8)) ?? ""
}

private func lengthen(_ path: String, to length: UInt64) throws {
    let file = try FileHandle(forWritingTo: URL(fileURLWithPath: path))
    try file.truncate(atOffset: length)
    try file.close()
}

/// 0.9.0 drops nothing when it starts a machine, but shows it 500 GB: the record must not take that away again.
@MainActor @Test func aDiskWrittenPastItsSizeByAnEarlierVersionIsNotShrunk() throws {
    let keep = try Keep("size-outgrown")
    let machine = try made(keep, 64)
    try lengthen(machine.disk, to: 70 << 30)
    let library = try startable(keep)
    #expect(!(try toldAtStart(library, machine)).contains("disk_bytes"))
    #expect(library.machines.first?.diskBytes == nil)
}

@MainActor @Test func aCommandLineCopiedForSuchADiskDoesNotShrinkItEither() throws {
    let keep = try Keep("size-outgrown-copy")
    let machine = try made(keep, 64)
    try lengthen(machine.disk, to: 70 << 30)
    keep.library.copyCommandLine(machine, to: NSPasteboard(name: .init("notvm-\(UUID().uuidString)")))
    #expect(keep.listed(machine)?.diskBytes == nil)
}

@MainActor @Test func aDiskMadeBiggerHereKeepsItsRecordUntilItOutgrowsThatToo() throws {
    let keep = try Keep("size-grown-here")
    let machine = try made(keep, 64)
    keep.library.grow(machine, toGigabytes: 128)
    let grown = try #require(keep.listed(machine))
    let library = try startable(keep)
    #expect(try toldAtStart(library, grown).contains("disk_bytes = 68719476736\n"))
}

/// Suspended by 0.9.0, which saw 500 GB, before the file ever passed the size picked.
@MainActor @Test func aStateSavedWithoutTheSizeIsResumedWithoutIt() throws {
    let keep = try Keep("size-suspended")
    let machine = try made(keep, 64)
    var record = machine
    record.diskBytes = nil
    try JSONEncoder().encode(record).write(
        to: keep.library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json"))
    try keep.file("\(machine.id.uuidString).img.suspend", "state", in: keep.disks)
    let library = try startable(keep)
    #expect(!(try toldAtStart(library, machine)).contains("disk_bytes"))
}

/// What `notvm snapshot` does to a raw disk on a restore: the file is as long as the one that was kept.
@MainActor @Test func aRestoreLeavesNoLongerADiskMadeHereThanTheFile() async throws {
    let keep = try Keep("size-restore")
    let machine = try made(keep, 64)
    keep.library.grow(machine, toGigabytes: 128)
    let tool = try keep.file("restore", "#!/bin/sh\n[ \"$3\" = restore ] && truncate -s 64g \"$2\"\nexit 0\n")
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    keep.library.binaryOverride = tool
    #expect(await keep.library.snapshot("restore", "mine", of: try #require(keep.listed(machine))))
    #expect(keep.listed(machine)?.diskGrown == nil)
    #expect(keep.listed(machine)?.diskBytes == 64 << 30)
}

/// Restoring the shorter snapshot and then the longer one brings the disk back as it was made here, size and all.
@MainActor @Test func aRestoreThatIsUndoneKeepsTheSize() async throws {
    let keep = try Keep("size-restore-undone")
    let machine = try made(keep, 64)
    keep.library.grow(machine, toGigabytes: 128)
    let tool = try keep.file("restore", """
        #!/bin/sh
        [ "$3" = restore ] || exit 0
        case "$4" in small) truncate -s 64g "$2";; large) truncate -s 128g "$2";; older) truncate -s 200g "$2";; esac
        """)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
    keep.library.binaryOverride = tool
    func restore(_ name: String) async throws {
        #expect(await keep.library.snapshot("restore", name, of: try #require(keep.listed(machine))))
    }
    try await restore("small")
    try await restore("large")
    #expect(keep.listed(machine)?.diskGrown == 128 << 30)
    let back = try #require(keep.listed(machine))
    #expect(keep.library.forgettingOutgrownSize(back).diskBytes == 64 << 30)
    // One longer than any made here was written by another, and still loses the size.
    try await restore("small")
    try await restore("older")
    let longer = try #require(keep.listed(machine))
    #expect(keep.library.forgettingOutgrownSize(longer).diskBytes == nil)
}

/// Run and shut down by 0.9.0, whose launch record stays. Btrfs grows from 300 GB to the 500 it saw without a write past
/// the 300, and does not open on the smaller drive again.
@MainActor @Test func aMachineAnEarlierVersionRanIsNotToldItsSizeAgain() throws {
    let keep = try Keep("size-ran")
    let machine = try made(keep, 300)
    var record = machine
    record.diskBytes = nil
    let file = keep.library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json")
    try JSONEncoder().encode(record).write(to: file)
    let library = try startable(keep)
    // Known as soon as the list is read: a copy made before the next start is not to have the size either.
    #expect(library.machines.first?.diskBytes == nil)
    #expect(!(try toldAtStart(library, machine)).contains("disk_bytes"))
}

/// One that ran here keeps its size, whether or not its launch record is still there.
@MainActor @Test func aMachineThatRanHereKeepsItsSize() throws {
    let keep = try Keep("size-ran-here")
    let machine = try made(keep, 300)
    let file = keep.library.folder.appendingPathComponent("\(machine.id.uuidString).launched.json")
    try JSONEncoder().encode(machine).write(to: file)
    #expect(try startable(keep).machines.first?.diskBytes == 300 << 30)
}

/// The welcome's card names the drive the next machine will have, not always the 500 GB one.
@Test func theWelcomeNamesTheDriveOfTheSizeNewMachinesGet() {
    #expect(Nameplate.drive(forDisk: 250) == "Samsung SSD 970 EVO Plus 250GB")
    #expect(Nameplate.drive(forDisk: 1000) == "Samsung SSD 970 EVO Plus 1TB")
    #expect(Nameplate.drive(forDisk: 64) == Nameplate.drive)
}
