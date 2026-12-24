import Testing

@testable import Notvm

@Test(arguments: [
    "ubuntu-24.04-amd64.iso", "Win11_x64.iso", "Win11_24H2_English_x64.iso", "Fedora-Server-dvd-x86_64-42.iso",
    "something-x86-64.iso", "debian-13.0.0-i386-netinst.iso", "old_i686.img", "AMD64.ISO", "x86.iso",
])
func anIntelImageIsWarnedOf(name: String) {
    #expect(IntelImage.looks(like: name))
}

@Test(arguments: [
    "debian-13.2.0-arm64-netinst.iso", "alpine-standard-3.22.0-aarch64.iso", "Win11_25H2_English_Arm64.iso",
    "tools-x86-and-arm64.iso", "maxx86box.iso", "x640.iso", "linux.iso", "amd64s.iso", "Install macOS.ipsw",
])
func otherImagesAreNotCalledIntel(name: String) {
    #expect(!IntelImage.looks(like: name))
}
