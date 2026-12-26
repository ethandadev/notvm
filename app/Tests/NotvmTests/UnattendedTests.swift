import Foundation
import Testing
@testable import Notvm

struct UnattendedTests {
    /// The same answers as `openssl passwd -6` gives.
    @Test func theHashIsTheOneEveryLinuxMakes() {
        #expect(PasswordHash.sha512("Hello world!", salt: "saltstring")
            == "$6$saltstring$svn8UoSVapNtMuq1ukKS4tPQd8iKwSMHWjl/O817G3uBnIFNjnQJuesI68u4OTLiBFdcbYEdFCoEOfaS35inz1")
        // A password longer than the hash's own blocks, not all ASCII, and a salt cut to its sixteen.
        let long = "Pässword with ünicode and a long tail that goes beyond sixty four bytes of key material, surely 12345"
        #expect(PasswordHash.sha512(long, salt: "saltstringsaltstring") == "$6$saltstringsaltst$pLXXZv1SWOg3BMhA63h6WAUB9J76OpVPn9unmToMJg/qZA1MA7sveT2A9kcAI9ma3QiXGY5x.sLFNzd9/YZP8/")
    }

    @Test func eachSaltIsNew() {
        #expect(PasswordHash.salt().count == 16)
        #expect(PasswordHash.salt() != PasswordHash.salt())
    }

    /// Checked with the system's own checker, which reads the file without mounting it.
    @Test func theDriveIsAFileSystemTheSystemAccepts() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).img")
        defer { try? FileManager.default.removeItem(at: file) }
        let drive = AnswerDrive.image(files: [
            ("EFI/boot/bootaa64.efi", Data(repeating: 1, count: 1_100_000)),
            ("EFI/debian/grub.cfg", Data("set timeout=0\n".utf8)),
            ("preseed.cfg", Data("d-i a b c\n".utf8)),
            ("empty", Data()),
        ])
        #expect(drive.count == AnswerDrive.size)
        try drive.write(to: file)
        let check = Process()
        check.executableURL = URL(fileURLWithPath: "/sbin/fsck_msdos")
        check.arguments = ["-n", file.path]
        check.standardOutput = FileHandle.nullDevice
        check.standardError = FileHandle.nullDevice
        try check.run()
        check.waitUntilExit()
        #expect(check.terminationStatus == 0)
    }
}
