import Foundation
import Testing

@testable import Notvm

/// An archive of `members`, in that order, made by the same `tar` an export uses.
private func archive(_ members: [(String, Data)], in folder: URL) throws -> URL {
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    for (name, data) in members { try data.write(to: folder.appendingPathComponent(name)) }
    let file = folder.appendingPathComponent("machine.notvm")
    let tar = Process()
    tar.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
    tar.arguments = ["-c", "-f", file.path, "-C", folder.path] + members.map { "./" + $0.0 }
    try tar.run()
    tar.waitUntilExit()
    #expect(tar.terminationStatus == 0)
    return file
}

private func folder() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("preview-\(UUID().uuidString)")
}

private let settings = Data(#"{"name":"Debian <1>","system":"Linux","cpus":4,"memoryGB":8}"#.utf8)
private let picture = Data(repeating: 9, count: 3000)

@Test func theFrontOfAnExportSaysWhatItIs() throws {
    let dir = folder()
    defer { try? FileManager.default.removeItem(at: dir) }
    let file = try archive([(MachinePreview.pictureName, picture), (MachinePreview.settingsName, settings),
                            ("disk.img", Data(count: 1 << 20))], in: dir)
    let preview = try #require(MachinePreview.read(file))
    #expect(preview == MachinePreview(name: "Debian <1>", system: "Linux", processors: 4, memoryGB: 8, picture: picture))
    #expect(preview.html.contains("Debian &lt;1&gt;") && preview.html.contains("cid:screen"))
    #expect(preview.html.contains("Linux · 4 processors · 8 GB of memory"))
}

@Test func onlyTheFrontOfTheArchiveIsNeeded() throws {
    let dir = folder()
    defer { try? FileManager.default.removeItem(at: dir) }
    let file = try archive([(MachinePreview.settingsName, Data(#"{"name":"One","system":"Linux","cpus":1}"#.utf8)),
                            ("disk.img", Data(repeating: 1, count: 1 << 20))], in: dir)
    // Cut off in the disk, which a reader that went through the archive would trip over.
    let handle = try FileHandle(forWritingTo: file)
    try handle.truncate(atOffset: 8192)
    try handle.close()
    let preview = try #require(MachinePreview.read(file))
    #expect(preview.html.contains("Linux · 1 processor<"))
    #expect(preview.size.height < MachinePreview(name: "", system: "", picture: picture).size.height)
}

@Test func anEarlierExportHasNoPictureAndOtherFilesNoPreview() throws {
    let dirs = [folder(), folder(), folder()]
    defer { for dir in dirs { try? FileManager.default.removeItem(at: dir) } }
    let old = try archive([(MachinePreview.settingsName, settings)], in: dirs[0])
    #expect(try #require(MachinePreview.read(old)).picture == nil)
    // Settings that are not at the front are not gone looking for.
    let other = try archive([("disk.img", picture), (MachinePreview.settingsName, settings)], in: dirs[1])
    #expect(MachinePreview.read(other) == nil)
    try FileManager.default.createDirectory(at: dirs[2], withIntermediateDirectories: true)
    let junk = dirs[2].appendingPathComponent("junk.notvm")
    for bytes in [Data(), Data("not a tar".utf8), Data(repeating: 0xff, count: 4096)] {
        try bytes.write(to: junk)
        #expect(MachinePreview.read(junk) == nil)
    }
}

@Test @MainActor func anExportCanBePreviewedAndShowsNoScreenOfAnEncryptedDisk() async throws {
    let keep = try Keep("preview")
    for (file, second, shown) in [("plain.img", nil, true), ("secret.nenc", nil, false),
                                  ("system.img", "data.nenc", false)] {
        var machine = Machine(name: file, system: .linux, disk: try keep.file(file).path)
        if let second { machine.secondDisk = try keep.file(second).path }
        try keep.add(machine)
        try picture.write(to: keep.library.picture(of: machine.id))
        let export = keep.folder.appendingPathComponent(file + ".notvm")
        #expect(await keep.library.export(machine, to: export))
        let preview = try #require(MachinePreview.read(export))
        #expect(preview.name == file && preview.system == "Linux")
        #expect(preview.picture == (shown ? picture : nil))
    }
}
