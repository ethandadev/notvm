import Foundation
import Testing

@testable import Notvm

@Test @MainActor func anotherFileIsOnlyReadOnceThePersonHasAgreed() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("others-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: dir) }
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    setenv("NOTVM_LIBRARY", dir.path, 1)
    let library = Library()
    let tool = dir.appendingPathComponent("notvm")
    // Says of an image what the test put beside it.
    try """
        #!/bin/sh
        if [ "$2" = needs ]; then cat "$3.needs" 2>/dev/null; else echo "$@" >> "\(dir.path)/args"; fi
        exit 0
        """.write(to: tool, atomically: true, encoding: .utf8)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: tool.path)
    library.binaryOverride = tool
    var questions: [String] = []
    var answer = false
    library.confirmFollow = { questions.append($0.title); return answer }
    func file(_ name: String) throws -> URL {
        let file = dir.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data([1]).write(to: file)
        return file
    }
    var imports: String { (try? String(contentsOf: dir.appendingPathComponent("args"), encoding: .utf8)) ?? "" }
    let (image, other, place) = (try file("a.qcow2"), try file("b.img"), dir.appendingPathComponent("new.img"))
    try Data((other.path + "\0").utf8).write(to: URL(fileURLWithPath: image.path + ".needs"))

    #expect(await !library.imported(image, to: place))
    #expect(questions == ["“a.qcow2” needs “b.img”. Use both?"] && imports == "" && library.problem == nil)
    answer = true
    #expect(await library.imported(image, to: place))
    #expect(imports == "img import \(image.path) \(place.path)\n")

    // What a machine lists is followed to under no name, and without asking.
    library.machines = [Machine(name: "m", system: .linux, disk: other.path)]
    questions = []
    #expect(await !library.imported(image, to: place))
    #expect(questions == [] && library.problem?.contains("b.img") == true)

    // A disk the library keeps may name nothing.
    let kept = try file("\(library.disks.lastPathComponent)/c.img")
    try FileManager.default.removeItem(at: dir.appendingPathComponent("args"))
    #expect(library.isKept(kept) && library.isKept(other) && !library.isKept(image))
    #expect(await library.imported(kept, to: place))
    #expect(imports == "img import --alone \(kept.path) \(place.path)\n")
}

@Test func everyFileAnImageNeedsIsInTheQuestion() {
    let image = URL(fileURLWithPath: "/x/y/a.vmdk")
    let one = Library.followQuestion(image, ["/x/y/sub/b.img"])
    #expect(one == FollowQuestion(title: "“a.vmdk” needs “sub/b.img”. Use both?", text: "", all: nil))
    // What turns text around, breaks a line or is not seen is written out.
    let odd = Library.followQuestion(image, ["/x/y/a\u{202E}b\u{2028}c\u{2029}d\ne\u{200B}", "/z/f"])
    #expect(odd.text == "a\\u{202E}b\\u{2028}c\\u{2029}d\\u{A}e\\u{200B}\n/z/f" && odd.all == nil)
    let names = (1...30).map { "s\($0).vmdk" }
    let many = Library.followQuestion(image, names.map { "/x/y/" + $0 })
    #expect(many.title == "“a.vmdk” needs 30 other files. Use them all?")
    #expect(many.text == names.prefix(8).joined(separator: "\n") + "\n…" && many.all == names.joined(separator: "\n"))
}
