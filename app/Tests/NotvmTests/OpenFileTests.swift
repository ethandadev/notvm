import Foundation
import Testing
import UniformTypeIdentifiers

@testable import Notvm

@MainActor @Test func anInstallerImageOpenedFillsNewMachine() async throws {
    let keep = try Keep("open-iso")
    let image = try keep.file("debian-13-arm64.iso")
    await keep.library.opened(image)?.value
    #expect(keep.library.creating)
    #expect(keep.library.openedImage == image)
    #expect(keep.library.machines.isEmpty)
    // While the welcome is up it is the welcome's, and no second sheet is asked for.
    keep.library.creating = false
    keep.library.openedImage = nil
    keep.library.welcoming = true
    await keep.library.opened(image)?.value
    #expect(keep.library.openedImage == image)
    #expect(!keep.library.creating)
}

@MainActor @Test func anExportedMachineOpenedIsImportedOnlyWhenTheAnswerIsYes() async throws {
    let keep = try Keep("open-notvm")
    let file = try keep.file("Work.notvm", "not an archive")
    var asked: [String] = []
    keep.library.confirmImport = {
        asked.append($0)
        return false
    }
    await keep.library.opened(file)?.value
    #expect(asked == ["Work"])
    #expect(keep.library.problem == nil)
    #expect(keep.library.machines.isEmpty)
    keep.library.confirmImport = { _ in true }
    await keep.library.opened(file)?.value
    // It is read then, and this one is no export.
    #expect(keep.library.problem != nil)
}

@Test func theInformationListDeclaresTheFilesTheAppOpens() throws {
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().appendingPathComponent("Info.plist")
    let info = try #require(PropertyListSerialization.propertyList(from: Data(contentsOf: file), format: nil)
        as? [String: Any])
    let exported = try #require(info["UTExportedTypeDeclarations"] as? [[String: Any]])
    #expect(exported.first?["UTTypeIdentifier"] as? String == "dev.ethanda.notvm.machine")
    let tags = exported.first?["UTTypeTagSpecification"] as? [String: [String]]
    #expect(tags?["public.filename-extension"] == ["notvm"])
    let documents = try #require(info["CFBundleDocumentTypes"] as? [[String: Any]])
    let ranked = Dictionary(documents.flatMap { type in
        (type["LSItemContentTypes"] as? [String] ?? []).map { ($0, type["LSHandlerRank"] as? String ?? "") }
    }, uniquingKeysWith: { a, _ in a })
    // Ours to own, and never the first choice for another's disc image. No raw disks.
    #expect(ranked == ["dev.ethanda.notvm.machine": "Owner", "public.iso-image": "Alternate",
                       "com.apple.itunes.ipsw": "Alternate"])
}

@MainActor @Test func aSecondImageOpenedAtOnceIsKeptAsAMachine() async throws {
    let keep = try Keep("open-two")
    try keep.fakeTool()
    let first = try keep.file("debian-13-arm64.iso")
    let second = try keep.file("fedora-43-aarch64.iso")
    await keep.library.opened(first)?.value
    await keep.library.opened(second)?.value
    #expect(keep.library.openedImage == first)
    #expect(keep.library.machines.map(\.installer) == [second.path])
    // Not asked about as one dropped on its own is: a form is already up.
    #expect(keep.library.trying == nil)
}
