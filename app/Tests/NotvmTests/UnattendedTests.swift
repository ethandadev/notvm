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

    @Test func theAnswersHoldTheHashAndNeverThePassword() {
        let account = Account(fullName: "Ann\nd-i evil string 1 \\", userName: "ann", password: "correct horse")
        let answers = DebianAnswers(account: account, desktop: .gnome, keyboard: .de, timeZone: "Europe/Berlin")
        #expect(account.passwordHash.hasPrefix("$6$"))
        #expect(answers.preseed.contains("passwd/user-password-crypted password \(account.passwordHash)\n"))
        #expect(!answers.preseed.contains("correct horse"))
        // The installer reads a backslash as its own, which once cut the last command in two.
        #expect(!answers.preseed.contains("\\"))
        #expect(answers.preseed.contains("xkb-keymap select de\n"))
        #expect(answers.preseed.contains("keyboard-configuration/variant select German\n"))
        #expect(answers.preseed.contains("standard, desktop, gnome-desktop\n"))
        // A name cannot add a line of its own.
        #expect(!answers.preseed.contains("\nd-i evil"))
        let drive = answers.drive(media: "abc", shim: Data([1]), grub: Data([2]))
        #expect(drive.range(of: Data("correct horse".utf8)) == nil)
    }

    /// Only the disk the machine was made with is ever named, and nothing agrees to taking a system apart.
    @Test func theInstallerIsGivenOneDisk() {
        let answers = DebianAnswers(account: Account(fullName: "A", userName: "a", password: "p"), desktop: .xfce)
        #expect(answers.preseed.contains("partman-auto/disk string /dev/nvme0n1\n"))
        #expect(!answers.preseed.contains("device_remove"))
        #expect(answers.preseed.contains("exit/poweroff boolean true\n"))
        #expect(DebianAnswers.menu(media: "abc").contains("search --no-floppy --file --set=media /.disk/id/abc\n"))
    }

    /// The command is run as the installer runs it, with folders of the test for the installer's.
    @Test func aStallingLineIsTriedAgain() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("d-i-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let conf = folder.appendingPathComponent("target/etc/apt/apt.conf.d")
        try FileManager.default.createDirectory(at: conf, withIntermediateDirectories: true)
        let command = DebianAnswers.patience
            .replacingOccurrences(of: "/usr/lib/", with: "\(folder.path)/lib/")
            .replacingOccurrences(of: "/target/", with: "\(folder.path)/target/")
        for arguments in [["-c", command], [folder.appendingPathComponent("lib/pre-pkgsel.d/05notvm").path]] {
            let shell = try Process.run(URL(fileURLWithPath: "/bin/sh"), arguments: arguments)
            shell.waitUntilExit()
            #expect(shell.terminationStatus == 0)
        }
        let written = try String(contentsOf: conf.appendingPathComponent("99notvm"), encoding: .utf8)
        #expect(written == "Acquire::Retries 10;\n")
        let answers = DebianAnswers(account: Account(fullName: "A", userName: "a", password: "p"), desktop: .xfce)
        #expect(answers.preseed.contains(
            "preseed/early_command string \(DebianAnswers.patience); \(DebianAnswers.watching)\n"))
    }

    /// Run with stand-ins for the installer's programs, on two drives that both carry the label: only the one of the
    /// answer drive's size is written into.
    @Test func theEndIsSaidOnTheAnswerDriveAlone() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("late-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let drives = [("sda", AnswerDrive.size), ("sdb", 2 * AnswerDrive.size)]
        for (name, size) in drives {
            let sys = folder.appendingPathComponent("block/\(name)")
            try FileManager.default.createDirectory(at: sys, withIntermediateDirectories: true)
            try Data("\(size / 512)\n".utf8).write(to: sys.appendingPathComponent("size"))
            try Data(count: size).write(to: folder.appendingPathComponent(name))
        }
        let stubs = [("list-devices", "[ $1 = disk ] && echo \(folder.path)/sda \(folder.path)/sdb"),
                     ("block-attr", "echo \(DebianAnswers.label)")]
        for (name, script) in stubs {
            let file = folder.appendingPathComponent(name)
            try Data("#!/bin/sh\n\(script)\n".utf8).write(to: file)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: file.path)
        }
        let command = DebianAnswers.finished
            .replacingOccurrences(of: "/sys/block/", with: "\(folder.path)/block/")
            .replacingOccurrences(of: "/target/", with: "\(folder.path)/target/")
        let shell = try Process.run(URL(fileURLWithPath: "/bin/sh"), arguments: ["-c", "PATH=\(folder.path):$PATH; " + command])
        shell.waitUntilExit()
        #expect(shell.terminationStatus == 0)
        #expect(Unattended.finished(folder.appendingPathComponent("sda")))
        #expect(try Data(contentsOf: folder.appendingPathComponent("sdb")) == Data(count: 2 * AnswerDrive.size))
        let answers = DebianAnswers(account: Account(fullName: "A", userName: "a", password: "p"), desktop: .xfce)
        #expect(answers.preseed.contains("preseed/late_command string \(DebianAnswers.finished)\n"))
    }

    /// The watcher, run with seconds for minutes and files of the test for what it reads: an installer that does nothing
    /// is given up with the reason its log gives, and one that goes on is left alone.
    @Test(arguments: [("choose-mirror[1]: WARNING **: mirror does not support the specified release (trixie)", true,
                       DebianAnswers.Trouble.network),
                      ("partman-auto: unable to satisfy all constraints", true, .disk), ("netcfg: all is well", true, .question),
                      ("netcfg: all is well", false, .network), ("partman: a disk of 1 GiB", true, .disk)])
    func aStandingInstallerIsGivenUp(log: String, routed: Bool, why: DebianAnswers.Trouble) async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("watch-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let sys = folder.appendingPathComponent("block/sda")
        try FileManager.default.createDirectory(at: sys, withIntermediateDirectories: true)
        func put(_ name: String, _ words: String, mode: Int = 0o600) throws {
            let file = folder.appendingPathComponent(name)
            try Data(words.utf8).write(to: file)
            try FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath: file.path)
        }
        try put("block/sda/size", "\(AnswerDrive.size / 512)\n")
        try Data(count: AnswerDrive.size).write(to: folder.appendingPathComponent("sda"))
        try put("list-devices", "#!/bin/sh\n[ $1 = disk ] && echo \(folder.path)/sda\n", mode: 0o700)
        try put("block-attr", "#!/bin/sh\necho \(DebianAnswers.label)\n", mode: 0o700)
        try put("diskstats", " 259 0 nvme0n1 1 0 8 0 1 0 4096 0 0 0 0\n")
        try put("netdev", "head\nhead\n    lo: 99999999 1\n  eth0: 100 1\n")
        try put("syslog", log + "\n")
        let system = folder.appendingPathComponent("block/nvme0n1")
        try FileManager.default.createDirectory(at: system, withIntermediateDirectories: true)
        try put("block/nvme0n1/size", log.hasSuffix("1 GiB") ? "2097152\n" : "1000000000\n")
        // The local network alone, and a default route on top of it where there is one.
        let local = "Iface Destination Gateway\neth0 0002000A 00000000\n"
        try put("route", local + (routed ? "eth0 00000000 0202000A\n" : ""))
        try put("route6", "\(String(repeating: "0", count: 32)) 00 0 00 0 0 0 0 00200200 lo\n")
        try put("watch.sh", DebianAnswers.watch.replacingOccurrences(of: "/sys/block/", with: "\(folder.path)/block/"))
        let shell = Process()
        shell.executableURL = URL(fileURLWithPath: "/bin/sh")
        shell.arguments = [folder.appendingPathComponent("watch.sh").path]
        shell.environment = [
            "PATH": "\(folder.path):/usr/bin:/bin", "NOTVM_EVERY": "1", "NOTVM_STILL": "2", "NOTVM_STILL_KNOWN": "2",
            "NOTVM_DISKSTATS": "\(folder.path)/diskstats", "NOTVM_NETDEV": "\(folder.path)/netdev",
            "NOTVM_SYSLOG": "\(folder.path)/syslog", "NOTVM_OFF": "touch \(folder.path)/off",
            "NOTVM_ROUTE": "\(folder.path)/route", "NOTVM_ROUTE6": "\(folder.path)/route6",
        ]
        try shell.run()
        defer { if shell.isRunning { shell.terminate() } }
        let drive = folder.appendingPathComponent("sda")
        // While more keeps coming in it is left alone.
        for received in 1...8 {
            try put("netdev", "head\nhead\n  eth0: \(received * 1_000_000) 1\n")
            try await Task.sleep(for: .milliseconds(500))
        }
        #expect(Unattended.trouble(drive) == nil)
        try await until("the watcher to give up") { !shell.isRunning }
        #expect(Unattended.trouble(drive) == why)
        #expect(!Unattended.finished(drive))
        #expect(FileManager.default.fileExists(atPath: folder.appendingPathComponent("off").path))
    }

    @Test func onlyDebianIsSetUpByItself() {
        #expect(Installer.all.filter(\.installsItself).map(\.name) == ["Debian (network install)"])
    }

    @Test func userNames() {
        for good in ["ann", "a1-b_c"] { #expect(Account.canBeUser(good)) }
        for bad in ["", "Ann", "1a", "root", "admin", "www-data", "ssh", "mysql", "a b", "systemd-x", String(repeating: "a", count: 33)] {
            #expect(!Account.canBeUser(bad))
        }
        #expect(Account.userName(from: "Zoë van Dam") == "zoe")
        #expect(Account.userName(from: "") == "")
    }

    @Test func anOldTimeZoneNameIsSaidAsItIsNow() {
        let account = Account(fullName: "A", userName: "a", password: "p")
        for (mac, debian) in [("Asia/Calcutta", "Asia/Kolkata"), ("Europe/Zaporozhye", "Europe/Kyiv"),
                              ("Europe/Berlin", "Europe/Berlin")] {
            let answers = DebianAnswers(account: account, desktop: .xfce, timeZone: mac)
            #expect(answers.preseed.contains("time/zone string \(debian)\n"))
        }
    }

    @Test func theKeyboardFollowsTheRegion() {
        #expect(DebianAnswers.Keyboard.of(region: "DE") == .de)
        #expect(DebianAnswers.Keyboard.of(region: "BR") == .us)
        #expect(DebianAnswers.Keyboard.of(region: nil) == .us)
    }
}
