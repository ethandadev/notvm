import AppKit
import Foundation

/// A virtual machine as the app remembers it.
struct Machine: Identifiable, Codable, Equatable {
    enum System: String, Codable, CaseIterable, Identifiable {
        case windows = "Windows"
        /// On Apple's Virtualization framework, not notvm's own engine.
        case macos = "macOS"
        case linux = "Linux"
        /// Anything else: the hardware is picked piece by piece.
        case custom = "Custom"
        var id: String { rawValue }

        /// What an installer or disk image of this name most likely holds.
        static func guess(from name: String) -> System {
            let name = name.lowercased()
            if name.hasSuffix(".ipsw") || name.contains("macos") || name.contains("universalmac") { return .macos }
            // "darwin" has "win" in it too.
            if name.contains("windows") || name.wholeMatch(of: #/(.*[^a-z])?win[ _-]?(7|8|10|11)?([^a-z].*)?/#) != nil {
                return .windows
            }
            if ["bsd", "haiku", "reactos", "plan9", "illumos"].contains(where: name.contains) || isOpenBSD(name) {
                return .custom
            }
            return .linux
        }

        /// Whether this is what OpenBSD calls its installer images, which name no system: `miniroot80.img`,
        /// `install80.iso`.
        static func isOpenBSD(_ name: String) -> Bool {
            name.lowercased().wholeMatch(of: #/(miniroot|install)[0-9]{2}\.(img|iso)/#) != nil
        }
    }

    /// What a new machine gets: no more than leaves the Mac working, however small the Mac.
    static let defaultCPUs = min(6, ProcessInfo.processInfo.processorCount)
    static let defaultMemoryGB = min(8, mostMemoryGB)
    /// The most memory a machine can be given.
    static let mostMemoryGB: Int = {
        let host = Int(ProcessInfo.processInfo.physicalMemory >> 30)
        return max(host / 2, host - 8)
    }()

    var id = UUID()
    var name: String
    var system: System
    var disk: String
    var cpus = Machine.defaultCPUs
    var memoryGB = Machine.defaultMemoryGB
    var width = 1920
    var height = 1200
    var sound = true
    /// Let the machine record from the Mac's microphone.
    var microphone: Bool?
    /// Give the machine a webcam that shows what the Mac's camera sees.
    var camera: Bool?
    var graphics = true
    var acceleration = false
    /// Vulkan as well as OpenGL, when 3D acceleration is on.
    var vulkan: Bool?
    /// How often in a row the 3D renderer crashed. The app keeps it, not the person: see `noteRenderer`.
    var rendererCrashes: Int?
    /// How many monitors the graphics card has, one window for each; one if not set.
    var monitors: Int?
    // Optional, so that a list saved by an earlier version still reads.
    /// An installer image, attached as a USB DVD drive.
    var installer: String?
    /// A second drive inside the machine, for data. Left out while changes are thrown away, since they would stay.
    var secondDisk: String?
    /// A folder of the Mac's that the machine can open.
    var share: String?
    var shareWritable: Bool?
    /// Share the clipboard and files with the machine, once a script is run in it.
    var helper: Bool?
    /// Offer the Mac's printers to the machine as a network printer.
    var printing: Bool?
    /// Open each document the machine prints to the PDF printer in Preview. Off unless the person turns it on: it hands
    /// a file the machine made to the Mac's PDF and image code. A machine saved before this existed has it off, as one
    /// that never asked for it does; printing itself, and the saved files, are as they were.
    var printingOpens: Bool?
    /// Run on a copy of the disk that is thrown away at power off.
    var disposable: Bool?
    /// Made to try an image in: deleted, with its disk, once it powers off.
    var throwaway: Bool?
    /// When a trial's empty disk was made, in seconds since 1970. Not every volume keeps the empty parts of a file out
    /// of its room, so that alone cannot tell whether the disk has been written to. 0 while the disk is being made.
    var trialDiskMade: Int?
    /// Let Linux give memory it has freed back to the Mac.
    var returnMemory: Bool?
    /// Give the machine a mouse, which has to be captured, rather than a pointer that follows the Mac's.
    var captureMouse: Bool?
    /// Give the machine a touchpad that is handed the fingers on the Mac's trackpad, so that two-finger scrolling,
    /// pinching and swipes work in it as on a laptop. Taken in place of the mouse's capture.
    var touchpad: Bool?
    /// Show notvm's own setup screen for two seconds at the start (F2 or Delete opens it). On unless turned off.
    var setupScreen: Bool?
    var fullScreen: Bool?
    /// Start in immersive mode, over the whole display with the whole keyboard.
    var immersive: Bool?
    /// The display, notch and shortcuts of immersive mode, where the machine has been given its own.
    var immersion: ImmersiveChoices?
    /// Start this machine when the app opens.
    var startWithApp: Bool?
    /// Set only on the copy a safe start runs, and so only in its launch record; never in the list (see `SafeStart.swift`).
    var safeStart: Bool?
    /// Kept as it is, to make new machines from: not started itself.
    var template: Bool?
    var notes: String?
    /// Leave out or change what tells the machine that it is virtual.
    var stealth: Bool?
    /// Names other than notvm's own for the hardware.
    var identity: Identity?
    /// For a machine passing for an Arm laptop: let it read that laptop's processor ID (`MIDR_EL1`) too. Linux
    /// machines do without being asked; Windows reads it as well, which has not been tried, so it is off until
    /// this says so.
    var armProcessorID: Bool?
    /// Unplug the network.
    var offline: Bool?
    /// Host-only or the private network between machines. Nil is the usual network.
    var reach: Reach?
    /// What the keyboard is taken for, where not a US one typing by place.
    var keyboard: Keyboard?
    /// A USB gamepad fed from the Mac's game controller, and a fingerprint reader that asks for Touch ID. Nil is none.
    var gamepad: Bool?
    var fingerprint: Bool?
    /// The gamepad is an XInput one, which rumbles. Nil is the ordinary one.
    var xinputGamepad: Bool?
    /// A USB ambient light sensor that reports the Mac's. Nil is none.
    var lightSensor: Bool?
    /// Play on the Mac the noise of the fan the machine is told of. Nil is silent.
    var fanNoise: Bool?
    /// Speed limits, in megabits a second.
    var downloadLimit: Int?
    var uploadLimit: Int?
    /// Run at low priority, leaving the fast cores to the Mac.
    var background: Bool?
    /// Which of the Mac's cores the machine runs on.
    var cores: Cores?
    /// Keep to the efficiency cores while the Mac runs on its battery.
    var batterySaver: Bool?
    /// A colour and a symbol of the person's choosing, by their names in `MachineLook`. Optional, so that a list saved by an
    /// earlier version still reads; one that the app does not know is as none.
    var accent: String?
    var glyph: String?
    /// Tell me with a notification when the machine has been idle this many minutes after being busy, such as when an
    /// install finishes. Nil is off.
    var notifyWhenQuiet: Int?
    /// Suspend the machine by itself, when it has been idle or its window out of sight for some minutes. Nil is off.
    var autoSuspend: AutoSuspend?

    struct AutoSuspend: Codable, Equatable {
        enum When: String, Codable, CaseIterable, Identifiable {
            case idle, unseen
            var id: String { rawValue }
        }
        var when = When.idle
        var minutes = 15
        static let minutesRange = 1...240
    }

    /// Suspend the machine when the Mac itself has sat idle, or its battery runs low. Nil is off.
    var macSuspend: MacSuspend?

    /// When the machine was last started, as far as the app saw it. Optional, so that a list saved by an earlier version
    /// still reads.
    var lastStarted: Date?
    /// How loud it is on the Mac, in percent, when it was turned down. Nil is full.
    var volume: Int?
    /// How long it has been on. Nil for one not seen on yet.
    var use: MachineUse?
    /// Kept at the top of the list. Nil is not.
    var pinned: Bool?
    /// The person's own labels for the machine, such as "work" or "testing". Nil is none.
    var tags: [String]?

    /// The name to sign in as over SSH, for the command the app offers. Not a secret, and not the Mac's.
    var sshUser: String?

    enum Cores: String, Codable, CaseIterable, Identifiable {
        case any, performance, efficiency
        var id: String { rawValue }
        var label: String {
            switch self {
            case .any: String(localized: "Any")
            case .performance: String(localized: "Performance")
            case .efficiency: String(localized: "Efficiency (slower, uses less power)")
            }
        }
    }
    /// The hardware of a custom machine.
    var custom: Hardware?
    /// The size of the disk the machine was made with, which its guest is told. Nil, as in every list saved before
    /// 1.0.0 and for a disk added as it is, leaves the guest the engine's 500 GB or the file's size, whichever is more.
    /// Never set for a machine that may have run without it (see `DiskSize.swift`).
    var diskBytes: UInt64?
    /// How long a raw disk was last made here: a file longer than this and `diskBytes` was written by another.
    var diskGrown: UInt64?
    /// The longest that was before a restore brought `diskGrown` down, which another restore may bring back.
    var diskGrownMost: UInt64?

    enum Network: String, Codable, CaseIterable, Identifiable {
        case intel = "Intel Ethernet"
        case usb = "USB Ethernet"
        case virtio = "VirtIO Ethernet"
        case none = "None"
        var id: String { rawValue }
    }

    struct Hardware: Codable, Equatable {
        var network = Network.intel
        var secureBoot = false
        var tpm = true
        var usb = true
    }

    /// Settings for people who are working on, or looking into, a machine.
    struct Developer: Codable, Equatable {
        /// Ports of the Mac that lead into the machine, as "2222:22, 8080:80".
        var forward = ""

        /// The pairs in `forward`, as "2222:22".
        var ports: [String] {
            forward.split(whereSeparator: { ", ".contains($0) }).map(String.init)
        }
        var capture = false
        var timings = false
        /// What notvm does, added to the machine's log. Optional, so that a list saved by an earlier version still reads.
        var debugLog: Bool?
        var mac = ""
        /// A file that overrides the identity the machine sees.
        var profile: String?
        /// A USB device of the Mac's to hand over, as "vendor:product".
        var usbDevice = ""
        /// More of `notvm`'s options, separated by spaces.
        var options = ""
        /// Put the machine's process in macOS's sandbox. Optional, so that a list saved by an earlier version still reads:
        /// only `false` says otherwise, for a machine that a gap in the sandbox's profile stops from working.
        var sandbox: Bool?
        /// The moment the machine's hardware clock starts at, rather than now. Optional, as are the two below, so that a
        /// list saved by an earlier version still reads.
        var startDate: Date?
        /// The clock stays at `startDate` rather than counting on from it.
        var clockFrozen: Bool?
        /// What the machine sends to time servers, which would put the clock right, is dropped. Only `false` lets it out.
        var blockTimeServers: Bool?

        /// `startDate` as `notvm --clock` takes it.
        var clock: String? {
            startDate.map { ISO8601DateFormatter().string(from: $0) }
        }

        /// The dates the clock can start at: it counts seconds since 1970 in 32 bits.
        static let startDates = Date(timeIntervalSince1970: 0)...Date(timeIntervalSince1970: TimeInterval(UInt32.max))
    }
    var developer: Developer?

    var names: Identity {
        get { identity ?? Identity() }
        set { identity = newValue == Identity() ? nil : newValue }
    }

    /// Whether the guest is told the processor of the Arm laptop it passes for, in place of an Apple core's.
    var reportsLaptopProcessor: Bool {
        guard system == .linux || system == .windows, Model.named(identity?.model)?.preset != nil else { return false }
        return system == .windows ? armProcessorID == true : true
    }

    var advanced: Developer {
        get { developer ?? Developer() }
        set { developer = newValue }
    }

    var hardware: Hardware {
        get { custom ?? Hardware() }
        set { custom = newValue }
    }

    /// Turning off the throwing away of changes keeps the machine too.
    var isThrowaway: Bool { throwaway == true && disposable == true }

    /// What cutting the machine's power loses, as the question asked before it says.
    var lostByCuttingPower: String {
        if isThrowaway {
            String(localized: "This throwaway machine, its disk and everything done in it will be deleted.")
        } else if disposable == true {
            String(localized: "Everything done since it started is thrown away.")
        } else {
            String(localized: "Work that is not saved is lost, as on a real computer.")
        }
    }

    var hasUSB: Bool { system != .macos && (system != .custom || hardware.usb) }

    /// Whether the app can work the machine: pause it, suspend it, type into it, take pictures of its screen and
    /// snapshots of its disk. A macOS machine runs on Apple's engine (notvm-mac), which opens no control socket, so
    /// all that can be asked of it is to show its window and to shut down.
    var hasControls: Bool { system != .macos }

    /// What `notvm-mac` is started with: a Mac has no firmware to choose and no hardware to swap.
    private func macArguments() -> [String] {
        var args = [
            "run", disk, "--cpus", String(cpus), "--mem", String(memoryGB * 1024),
            "--screen", "\(width)x\(height)", "--title", name,
        ]
        // A restore image is installed from, once; anything else is a drive to plug in.
        if let installer {
            args += [installer.lowercased().hasSuffix(".ipsw") ? "--install" : "--usb-image", installer]
        }
        if fullScreen == true { args.append("--fullscreen") }
        if let share { args += [shareWritable == true ? "--share" : "--share-ro", share] }
        if offline == true { args.append("--no-net") }
        if !sound { args.append("--no-audio") } else if microphone == true { args.append("--microphone") }
        return args
    }

    /// What `notvm` has not been tried with inside the sandbox, and so leaves out of it unless told (see
    /// `docs/sandbox.md`): the microphone, the camera and Touch ID, which macOS asks permission for, and Vulkan.
    var hasNotBeenTriedInTheSandbox: Bool {
        (sound && microphone == true) || (camera == true && hasUSB)
            || (system != .windows && graphics && acceleration && vulkan == true)
            || (fingerprint == true && canHaveFingerprintReader)
    }

    /// The window and the 3D acceleration of every machine here run in the sandbox, so that a machine that gets out of its
    /// virtual hardware finds only the files it was given. `--sandbox` makes that a refusal to start if it cannot be had,
    /// rather than a quiet run without; it is left off for what has not been tried, which `notvm` leaves out itself.
    /// A machine that a gap in the profile stops from working has `--no-sandbox`, from its developer settings.
    var sandboxOption: [String] {
        if advanced.sandbox == false { return ["--no-sandbox"] }
        return hasNotBeenTriedInTheSandbox ? [] : ["--sandbox"]
    }

    /// Whether the machine has a network to reach the shared folder over.
    var hasNetwork: Bool { isConnected && reach != .machines }

    /// Where the machine finds the shared folder. A hidden machine is on a network of its own.
    var shareAddress: String? { hidden ? nil : "http://10.0.2.2/" }

    /// Hiding has only been tried with Linux, so a Windows machine never does it.
    var hidden: Bool { stealth == true && system != .macos }

    /// Whether the machine has the virtio graphics adapter. A hidden machine leaves it out, unless 3D acceleration is
    /// on as well: that is asked for on purpose, needs the adapter, and cannot disguise it.
    var showsGraphicsAdapter: Bool { graphics && (!hidden || acceleration) }

    /// The most monitors `notvm` gives a machine.
    static let mostMonitors = 4

    /// The monitors the machine is started with: more than one only with the graphics adapter, which Linux has a driver
    /// for and Windows none.
    var monitorCount: Int {
        guard system == .linux || system == .custom, showsGraphicsAdapter else { return 1 }
        return min(max(monitors ?? 1, 1), Machine.mostMonitors)
    }

    /// The machine an archive describes, as far as an archive is to be believed: its name, system and sizes. What lets a
    /// machine out to the Mac (a folder, a drive, the microphone, the camera, a helper, options handed to the program)
    /// is for the person who owns the Mac to give, so everything else starts as it does for a new machine. The disk is
    /// left for the caller, which knows where the file went.
    func imported() -> Machine {
        // The name goes on a command line that can be copied into a terminal, which acts on control characters.
        let shown = name.unicodeScalars.filter {
            ![.control, .lineSeparator, .paragraphSeparator].contains($0.properties.generalCategory)
                && !$0.properties.isBidiControl
        }
        let title = String(String(String.UnicodeScalarView(shown))
            .trimmingCharacters(in: .whitespacesAndNewlines).prefix(64))
        var clean = Machine(name: title.isEmpty ? "Imported machine" : title, system: system, disk: "")
        clean.cpus = min(max(cpus, 1), ProcessInfo.processInfo.processorCount)
        clean.memoryGB = min(max(memoryGB, 1), max(Machine.mostMemoryGB, 2))
        clean.width = min(max(width, 640), 6144)
        clean.height = min(max(height, 480), 3456)
        clean.graphics = graphics
        clean.sound = sound
        clean.acceleration = acceleration
        clean.vulkan = vulkan
        clean.monitors = monitors.map { min(max($0, 1), Machine.mostMonitors) }
        // Which laptop it passes for, and whether it hides, give it nothing of the Mac's, and the system inside saw
        // them. Names typed by hand are not carried.
        if let model = identity?.model, Model.named(model) != nil { clean.identity = Identity(model: model) }
        clean.stealth = stealth == true ? true : nil
        // What the machine may not reach stays so. The private network is one that other machines here are on, so a
        // machine of it starts offline as well, until its owner turns that off.
        clean.reach = reach
        clean.offline = offline == true || reach == .machines ? true : nil
        if system == .custom { clean.custom = custom }
        // The system on the disk was made for this size. No more than 16 TiB: an archive is not to be believed further.
        clean.diskBytes = diskBytes.flatMap { (1...(1 << 44)).contains($0) ? $0 : nil }
        clean.diskGrown = diskGrown.flatMap { (1...(1 << 44)).contains($0) ? $0 : nil }
        clean.diskGrownMost = diskGrownMost.flatMap { (1...(1 << 44)).contains($0) ? $0 : nil }
        return clean
    }

    /// The command line of `notvm` for this machine. `verbose` is the app's debug log for every machine, and `lan`
    /// the folder that the machines of the private network meet in. `bridge` is an interface of the Mac's to put the
    /// machine on instead, which takes `sudo` and so is only ever copied, never started from here.
    func arguments(
        firmware: String, capture: String, identity: String? = nil, window: [String] = [], verbose: Bool = false,
        lan: String = "", bridge: String? = nil
    ) -> [String] {
        if system == .macos { return macArguments() }
        var args = [
            "--firmware", firmware, "--disk", disk, "--cpus", String(cpus), "--mem", String(memoryGB * 1024),
            "--screen", "\(width)x\(height)", "--window", "--title", name,
            // Or an installer may run on the serial console while the window shows its boot menu.
            "--no-serial-console",
        ]
        // Not tried inside the sandbox with a bridge, so left to `notvm`, which keeps it out.
        args += bridge == nil ? sandboxOption : sandboxOption.filter { $0 != "--sandbox" }
        if touchpad == true, canHaveTouchpad {
            args += ["--pointer", "touchpad"]
        } else if captureMouse == true {
            args += ["--pointer", "mouse"]
        }
        if setupScreen == false { args.append("--no-setup-screen") }
        if fullScreen == true { args.append("--fullscreen") }
        if immersive == true { args.append("--immersive") }
        args += window
        switch system {
        case .macos: break
        case .windows:
            // Windows on arm64 has a driver for the USB adapter and none for the Intel card.
            // Windows also takes a PC's hardware clock to show local time.
            args += ["--secure-boot", "--nic", "usb", "--local-clock"]
            // Windows draws on the screen its firmware set up, and has no use for the adapter Linux needs.
            if hidden { args.append("--no-usb-display") }
        case .linux:
            if showsGraphicsAdapter { args.append("--gpu") }
            if monitorCount > 1 { args += ["--monitors", String(monitorCount)] }
        case .custom:
            if showsGraphicsAdapter { args.append("--gpu") }
            if monitorCount > 1 { args += ["--monitors", String(monitorCount)] }
            switch hardware.network {
            // Said aloud for an Arm laptop's machine, whose network the engine would otherwise put on USB.
            case .intel: if Model.named(self.identity?.model)?.preset != nil { args += ["--nic", "intel"] }
            // The USB adapter needs USB; without it there is no network at all.
            case .usb: args += hardware.usb ? ["--nic", "usb"] : ["--no-net"]
            // Not on a machine that hides it is virtual, which this card would tell; it has the USB one then.
            case .virtio: if !hidden { args += ["--nic", "virtio"] }
            case .none: args.append("--no-net")
            }
            if hardware.secureBoot { args.append("--secure-boot") }
            if !hardware.tpm { args.append("--no-tpm") }
            if !hardware.usb { args.append("--no-usb") }
        }
        if offline == true, !args.contains("--no-net") { args.append("--no-net") }
        // The usual network's own: none of it goes with the private one.
        let usual = reach != .machines || bridge != nil
        // What the NAT serves at its gateway, which a bridged guest has not got either.
        let served = usual && bridge == nil && !args.contains("--no-net")
        if let bridge {
            args += ["--bridge", bridge]
        } else if let reach, !args.contains("--no-net") {
            args += reach == .hostOnly ? ["--host-only"] : ["--vm-network", lan]
        }
        if usual, let downloadLimit { args += ["--net-down", String(downloadLimit)] }
        if usual, let uploadLimit { args += ["--net-up", String(uploadLimit)] }
        if background == true { args.append("--background") }
        if let cores, cores != .any { args += ["--cores", cores.rawValue] }
        if batterySaver == true { args.append("--battery-saver") }
        if !sound { args.append("--no-audio") }
        // Neither does anything without its hardware: the sound card for one, USB for the other.
        if sound, microphone == true { args.append("--microphone") }
        if camera == true, hasUSB { args.append("--camera") }
        args += inputOptions
        args += senseOptions
        if system != .windows, !hidden, returnMemory == true { args.append("--balloon") }
        if let installer { args += ["--usb-image", installer] }
        if let secondDisk, disposable != true { args += ["--second-disk", secondDisk] }
        if let share {
            let writable = shareWritable == true
            // Over the network, which every system can open with what it comes with.
            if served { args += [writable ? "--web-share" : "--web-share-ro", share] }
            // Linux can also mount it directly, through a device that says it is virtual.
            if system != .windows, !hidden { args += [writable ? "--share" : "--share-ro", share] }
        }
        if helper == true, served { args.append("--helper") }
        if printing == true, served {
            args.append("--printing")
            if printingOpens == true { args.append("--print-open") }
        }
        if disposable == true { args.append("--disposable") }
        if hidden { args.append("--stealth") }
        let extra = advanced
        if usual, bridge == nil { for ports in extra.ports { args += ["--forward", ports] } }
        if extra.capture { args += ["--pcap", capture] }
        if extra.timings { args.append("--timings") }
        if extra.debugLog == true || verbose { args.append("--verbose") }
        if !extra.mac.isEmpty { args += ["--mac", extra.mac] }
        if let clock = extra.clock {
            args += ["--clock", clock]
            if extra.clockFrozen == true { args += ["--clock-run", "frozen"] }
            if extra.blockTimeServers != false, served { args.append("--block-ntp") }
        }
        // Before the developer's own file, which therefore counts over it.
        if let identity { args += ["--profile", identity] }
        if reportsLaptopProcessor { args += ["--midr", "profile"] }
        if let profile = extra.profile { args += ["--profile", profile] }
        if !extra.usbDevice.isEmpty { args += ["--usb", extra.usbDevice] }
        // Last, so that they can override what came before.
        args += extra.options.split(separator: " ").map(String.init)
        return args
    }
}

/// Screen sizes offered, the common ones of laptops and monitors.
/// A USB device plugged into the Mac, as `notvm --usb list` names it.
struct USBDevice: Hashable, Identifiable {
    let id: String
    let name: String

    /// From lines of `vendor:product name`; anything else, such as the line saying there are none, is left out.
    static func list(from output: String) -> [USBDevice] {
        output.split(separator: "\n").compactMap { line in
            let words = line.split(separator: " ", maxSplits: 1)
            guard let id = words.first, id.wholeMatch(of: #/[0-9a-fA-F]{4}:[0-9a-fA-F]{4}/#) != nil else { return nil }
            var name = words.count > 1 ? words[1].trimmingCharacters(in: .whitespaces) : ""
            // The list says how fast each one is, which means little to a person.
            if let speed = name.firstMatch(of: #/^[A-Za-z]+ speed/#) { name.removeSubrange(speed.range) }
            name = name.trimmingCharacters(in: .whitespaces)
            return USBDevice(id: String(id), name: name.isEmpty ? String(id) : name)
        }
    }
}

extension ScreenSize {
    /// The pixels of the display the app is on, if a machine can have a screen that large.
    @MainActor static var ofThisMac: ScreenSize? {
        guard let screen = NSScreen.main else { return nil }
        let pixels = screen.convertRectToBacking(screen.frame).size
        let size = ScreenSize(width: Int(pixels.width) & ~7, height: Int(pixels.height) & ~1)
        return size.width <= 6144 && size.height <= 3456 ? size : nil
    }
}

struct ScreenSize: Hashable, Identifiable {
    let width: Int
    let height: Int
    var id: String { "\(width)x\(height)" }
    var label: String { "\(width) × \(height)" }

    static let all = [
        ScreenSize(width: 1280, height: 800), ScreenSize(width: 1920, height: 1200),
        ScreenSize(width: 2560, height: 1440), ScreenSize(width: 2560, height: 1600),
        ScreenSize(width: 3024, height: 1890),
    ]
}
