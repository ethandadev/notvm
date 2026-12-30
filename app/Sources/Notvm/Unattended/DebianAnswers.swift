import Foundation

/// The account a system is to be installed with. The password is not kept: only its hash, made as this is.
struct Account: Equatable, Sendable {
    var fullName: String
    var userName: String
    let passwordHash: String

    init(fullName: String, userName: String, password: String) {
        // A new line in a name would be a line of its own in the answers, and a backslash joins two.
        self.fullName = String(fullName.unicodeScalars.filter {
            !CharacterSet.controlCharacters.union(.newlines).contains($0) && $0 != "\\"
        }.map(Character.init)).trimmingCharacters(in: .whitespaces)
        self.userName = userName
        passwordHash = PasswordHash.sha512(password)
    }

    /// Names the installer refuses for a person: its own list (`reserved-usernames` of user-setup), and some the
    /// installed system has besides.
    private static let taken: Set<String> = [
        "root", "daemon", "bin", "sys", "sync", "games", "man", "lp", "mail", "news", "uucp", "proxy", "backup",
        "list", "irc", "nobody", "admin", "adm", "tty", "disk", "kmem", "dialout", "fax", "voice", "cdrom", "floppy",
        "tape", "sudo", "audio", "dip", "operator", "src", "shadow", "utmp", "video", "sasl", "plugdev", "staff",
        "users", "nogroup", "messagebus", "sshd", "avahi", "polkitd", "lightdm", "colord", "geoclue", "www-data",
        "gnats", "netplan", "ftn", "mysql", "tac-plus", "alias", "qmail", "qmaild", "qmails", "qmailr", "qmailq",
        "qmaill", "qmailp", "asterisk", "vpopmail", "vchkpw", "slurm", "hacluster", "haclient", "grsec-tpe",
        "grsec-sock-all", "grsec-sock-clt", "grsec-sock-srv", "grsec-proc", "ceph", "opensrf", "libvirt-qemu",
        "Debian-exim", "bind", "crontab", "cupsys", "dcc", "dhcp", "dictd", "dnsmasq", "dovecot", "fetchmail",
        "firebird", "ftp", "fuse", "gdm", "haldaemon", "hplilp", "identd", "input", "jwhois", "klog", "kvm",
        "lpadmin", "mythtv", "netdev", "powerdev", "radvd", "render", "saned", "sbuild", "scanner", "slocate", "ssh",
        "ssl-cert", "sslwrap", "statd", "syslog", "telnetd", "tftpd",
    ]

    /// Whether the installer takes `name` for a person: lower-case letters, digits, `-` and `_`, a letter first.
    static func canBeUser(_ name: String) -> Bool {
        name.wholeMatch(of: #/[a-z][a-z0-9_-]{0,31}/#) != nil && !taken.contains(name) && !name.hasPrefix("systemd-")
    }

    /// A user name made of a person's name, to start the field with.
    static func userName(from fullName: String) -> String {
        let plain = fullName.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: nil)
        let first = plain.split(separator: " ").first.map(String.init) ?? ""
        return String(first.filter { $0.isASCII && ($0.isLetter || $0.isNumber) }
            .drop { $0.isNumber }.prefix(32))
    }
}

/// What the Debian installer is told, so that it asks nothing: the answers, and the menu of the boot loader that starts
/// it with them.
struct DebianAnswers: Equatable, Sendable {
    enum Desktop: String, CaseIterable, Sendable {
        case xfce, gnome

        var title: String { self == .xfce ? "Xfce" : "GNOME" }
        var task: String { "\(rawValue)-desktop" }

        /// The ones the sheet lists: those whose whole installation has been seen.
        static let verified: [Desktop] = [.xfce]
    }

    /// A keyboard of the Mac and what the installer calls it.
    enum Keyboard: String, CaseIterable, Sendable {
        case us, gb, de, fr, es, jp

        var title: String {
            switch self {
            case .us: String(localized: "US English")
            case .gb: String(localized: "British")
            case .de: String(localized: "German")
            case .fr: String(localized: "French")
            case .es: String(localized: "Spanish")
            case .jp: String(localized: "Japanese")
            }
        }

        /// What the installed system calls its plain layout, asked for again while the desktop is installed.
        var variant: String {
            switch self {
            case .us: "English (US)"
            case .gb: "English (UK)"
            case .de: "German"
            case .fr: "French"
            case .es: "Spanish"
            case .jp: "Japanese"
            }
        }

        /// The one most likely in use where the Mac is.
        static func of(region: String?) -> Keyboard { region.flatMap { Keyboard(rawValue: $0.lowercased()) } ?? .us }
    }

    var account: Account
    var desktop: Desktop
    var keyboard: Keyboard = .us
    var timeZone = TimeZone.current.identifier

    /// Time zone names a Mac may still use that Debian's `tzdata` has no more, with those they have now. The
    /// installer sets no time zone at all for one it does not know.
    private static let renamed = [
        "America/Godthab": "America/Nuuk", "Antarctica/South_Pole": "Pacific/Auckland", "Asia/Calcutta": "Asia/Kolkata",
        "Asia/Choibalsan": "Asia/Ulaanbaatar", "Asia/Katmandu": "Asia/Kathmandu", "Asia/Rangoon": "Asia/Yangon",
        "Europe/Kiev": "Europe/Kyiv", "Europe/Uzhgorod": "Europe/Kyiv", "Europe/Zaporozhye": "Europe/Kyiv",
        "Pacific/Enderbury": "Pacific/Kanton", "Pacific/Ponape": "Pacific/Pohnpei", "Pacific/Truk": "Pacific/Chuuk",
    ]

    /// The disk the machine was made with. The installer is given no other to erase.
    static let disk = "/dev/nvme0n1"
    /// The label of the drive the answers are on. Not the name alone: a stick of a person's may well carry that.
    static let label = "NOTVMANSWER"
    /// What the installer writes into the last sector of that drive once it is done, and at which sector.
    static let done = "NOTVM-INSTALLED"
    static let doneSector = AnswerDrive.size / 512 - 1

    /// Run before anything else: have the step that fetches the desktop first tell apt to try a file ten times where it
    /// would try three, as a line that stalls would otherwise end the install at a question. `pkgsel` runs what is in
    /// its folder before it fetches.
    static let patience = "f=/usr/lib/pre-pkgsel.d/05notvm; mkdir -p /usr/lib/pre-pkgsel.d; echo '#!/bin/sh' >$f; "
        + "echo \"echo 'Acquire::Retries 10;' >/target/etc/apt/apt.conf.d/99notvm\" >>$f; chmod +x $f"

    /// Write `word` into the last sector of the drive the answers are on. The drive is the one with both its label and its
    /// size, so that nothing is written into another.
    /// No backslash in here: the installer reads one in an answer as its own, and `\n` becomes the end of a line.
    private static func mark(_ word: String) -> String {
        "for d in $(list-devices disk; list-devices usb-partition); do "
            + "[ \"$(block-attr --label $d 2>/dev/null)\" = \(label) ] "
            + "&& [ \"$(cat /sys/block/${d##*/}/size 2>/dev/null)\" = \(AnswerDrive.size / 512) ] "
            + "&& echo \"\(word)\" | dd of=$d bs=512 seek=\(doneSector) conv=notrunc; done"
    }

    /// Run last of all: say on the drive that the end was reached.
    static let finished = "rm -f /target/etc/apt/apt.conf.d/99notvm; \(mark(done)); true"

    /// What the watcher writes, with a reason after it, when it gives an installation up.
    static let failed = "NOTVM-FAILED"
    /// Why it was given up.
    enum Trouble: String, CaseIterable, Sendable {
        case network, disk, question
    }

    /// A program that runs beside the installer and ends an installation that nothing else would: every failure of the
    /// installer is a question it waits at for ever. One that has neither written to the disk nor received from the
    /// network for ten minutes is at such a question, or five where its log already says what went wrong. It then says
    /// why on the drive and turns the machine off.
    static let watch = """
        #!/bin/sh
        every=${NOTVM_EVERY:-30}
        mark=0
        still=0
        while sleep $every; do
            now=$(( $(awk '$3 == "nvme0n1" { s = $10 } END { print s + 0 }' ${NOTVM_DISKSTATS:-/proc/diskstats}) * 512 \\
                + $(awk 'NR > 2 && $1 !~ /^lo:/ { sub(/^[^:]*:/, ""); s += $1 } END { printf "%d", s }' ${NOTVM_NETDEV:-/proc/net/dev}) ))
            # A counter that starts again, as when a driver is loaded anew, is movement too.
            if [ $now -lt $mark ] || [ $(( now - mark )) -ge 262144 ]; then
                mark=$now
                still=0
                continue
            fi
            still=$(( still + every ))
            why=question
            limit=${NOTVM_STILL:-600}
            # With no card, or no way out of the local network, the screen says so and the log does not.
            routes=$(awk '$2 == "00000000"' ${NOTVM_ROUTE:-/proc/net/route}
                awk '$1 ~ /^0+$/ && $2 == "00" && $NF != "lo"' ${NOTVM_ROUTE6:-/proc/net/ipv6_route})
            log=${NOTVM_SYSLOG:-/var/log/syslog}
            # That the disk could not be partitioned is not in the log, but a disk this small (under 8 GB) is why.
            size=$(cat /sys/block/nvme0n1/size 2>/dev/null)
            if grep -qiE 'no space left|too small|not enough space|unable to satisfy|no root file system' $log; then
                why=disk
                limit=${NOTVM_STILL_KNOWN:-300}
            elif [ -z "$routes" ] || grep -qiE 'bad archive mirror|bad mirror|mirror does not support|could not resolve|failure resolving|unable to resolve|bad address|failed to fetch|network is unreachable|network autoconfiguration failed|no network interfaces' $log; then
                why=network
                limit=${NOTVM_STILL_KNOWN:-300}
            elif [ ${size:-0} -gt 0 ] && [ $size -lt 15625000 ]; then
                why=disk
                limit=${NOTVM_STILL_KNOWN:-300}
            fi
            [ $still -ge $limit ] && break
        done
        \(mark("\(failed) $why"))
        sync
        ${NOTVM_OFF:-poweroff -f}

        """

    /// Start it, away from the installer's own channels, which it would otherwise hold open.
    static let watching = "sh /notvm-watch.sh </dev/null >/dev/null 2>&1 3>&- &"

    var preseed: String {
        let answers: [(owner: String, question: String, kind: String, value: String)] = [
            ("d-i", "preseed/early_command", "string", "\(Self.patience); \(Self.watching)"),
            ("d-i", "debian-installer/locale", "string", "en_US.UTF-8"),
            ("d-i", "keyboard-configuration/xkb-keymap", "select", keyboard.rawValue),
            // The package of the installed system asks on its own, whatever the installer was told above, and the
            // installation stands at its question until a person answers it.
            ("keyboard-configuration", "keyboard-configuration/layoutcode", "string", keyboard.rawValue),
            ("keyboard-configuration", "keyboard-configuration/variant", "select", keyboard.variant),
            ("d-i", "netcfg/choose_interface", "select", "auto"),
            ("d-i", "netcfg/get_hostname", "string", "debian"),
            ("d-i", "netcfg/get_domain", "string", ""),
            ("d-i", "netcfg/hostname", "string", "debian"),
            ("d-i", "mirror/country", "string", "manual"),
            ("d-i", "mirror/http/hostname", "string", "deb.debian.org"),
            ("d-i", "mirror/http/directory", "string", "/debian"),
            ("d-i", "mirror/http/proxy", "string", ""),
            ("d-i", "passwd/root-login", "boolean", "false"),
            ("d-i", "passwd/user-fullname", "string", account.fullName),
            ("d-i", "passwd/username", "string", account.userName),
            ("d-i", "passwd/user-password-crypted", "password", account.passwordHash),
            ("d-i", "clock-setup/utc", "boolean", "true"),
            ("d-i", "time/zone", "string", Self.renamed[timeZone] ?? timeZone),
            ("d-i", "clock-setup/ntp", "boolean", "true"),
            // The new disk, whole. Nothing here says yes to taking apart what another system left, so a disk that had
            // something on it would stop at a question.
            ("d-i", "partman-auto/disk", "string", Self.disk),
            ("d-i", "partman-auto/method", "string", "regular"),
            ("d-i", "partman-auto/choose_recipe", "select", "atomic"),
            ("d-i", "partman-partitioning/confirm_write_new_label", "boolean", "true"),
            ("d-i", "partman/choose_partition", "select", "finish"),
            ("d-i", "partman/confirm", "boolean", "true"),
            ("d-i", "partman/confirm_nooverwrite", "boolean", "true"),
            ("d-i", "apt-setup/cdrom/set-first", "boolean", "false"),
            ("tasksel", "tasksel/first", "multiselect", "standard, desktop, \(desktop.task)"),
            ("popularity-contest", "popularity-contest/participate", "boolean", "false"),
            ("d-i", "grub-installer/only_debian", "boolean", "true"),
            ("d-i", "grub-installer/bootdev", "string", Self.disk),
            ("d-i", "finish-install/reboot_in_progress", "note", ""),
            // Off rather than round again, so that the app can take the installer and the answers out first.
            ("d-i", "debian-installer/exit/poweroff", "boolean", "true"),
            ("d-i", "preseed/late_command", "string", Self.finished),
        ]
        return answers.map { "\($0.owner) \($0.question) \($0.kind) \($0.value)\n" }.joined()
    }

    /// The boot loader's menu, which has none: it starts the installer of the image with the identifier `media` (the
    /// name of the file in its `.disk/id`), with the answers put beside the installer's own files.
    static func menu(media: String) -> String {
        """
        set timeout=0
        search --no-floppy --file --set=media /.disk/id/\(media)
        linux ($media)/install.a64/vmlinuz auto=true priority=critical --- quiet
        initrd ($media)/install.a64/gtk/initrd.gz newc:preseed.cfg:($root)/preseed.cfg newc:notvm-watch.sh:($root)/watch.sh
        boot

        """
    }

    /// The drive: the image's own signed boot loader, which looks for its menu here, the menu and the answers.
    func drive(media: String, shim: Data, grub: Data) -> Data {
        AnswerDrive.image(label: Self.label, files: [
            ("EFI/boot/bootaa64.efi", shim),
            ("EFI/boot/grubaa64.efi", grub),
            ("EFI/debian/grub.cfg", Data(Self.menu(media: media).utf8)),
            ("preseed.cfg", Data(preseed.utf8)),
            ("watch.sh", Data(Self.watch.utf8)),
        ])
    }
}
