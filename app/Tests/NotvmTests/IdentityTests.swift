import Foundation
import Testing

@testable import Notvm

@Test func anUntouchedIdentityWritesNoProfile() {
    #expect(Identity().profile(seed: UUID()) == nil)
    #expect(Identity(gpu: "Something").profile(seed: UUID()) == nil)
}

@Test func typedNamesCountOverTheModels() {
    let seed = UUID()
    let profile = Identity(model: "Dell XPS 15", maker: "Acme", product: "Rocket 9").profile(seed: seed)!
    #expect(profile.contains("manufacturer = \"Acme\""))
    #expect(!profile.contains("Dell Inc.\"\nproduct"))
    #expect(profile.contains("product_name = \"Rocket 9\""))
    #expect(profile.contains("bios_vendor = \"Dell Inc.\""))
    #expect(profile.contains("uuid = \"\(seed.uuidString)\""))
    #expect(profile.components(separatedBy: "product_name").count == 2)
}

@Test func namesCannotBreakOutOfTheirQuotes() {
    #expect(Identity.clean("a\"b'c\\d#e\nf é") == "abcdef")
    #expect(Identity.clean("   ") == nil)
    let line = Identity(gpu: "x'; rm -rf /; '", gpuMaker: "Intel").renameGraphics
    #expect(line.contains("force_gl_renderer=\"x; rm -rf /;\""))
    #expect(line.hasSuffix("| sudo tee -a /etc/environment"))
}
