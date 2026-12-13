// notvm-mac: macOS machines, on Apple's Virtualization framework. notvm's own engine boots machines the way a PC
// boots, which macOS does not; this is the one way Apple gives to run it.
//
// A machine is its disk, and beside it what makes it that machine: `.aux` (its boot memory), `.hardware` (the model of
// Mac it is) and `.machine` (its serial number).
import AppKit
import Virtualization

func say(_ line: String) {
    print("notvm: \(line)")
    fflush(stdout)
}

func fail(_ line: String) -> Never {
    say(line)
    exit(1)
}

let usage = """
    usage: notvm-mac latest
           notvm-mac run <disk> [--install <ipsw>] [--cpus n] [--mem MiB] [--screen WxH] [--title name]
                           [--share dir | --share-ro dir] [--usb-image file] [--no-net] [--no-audio] [--microphone]
                           [--fullscreen]
    """

struct Options {
    var disk = ""
    var install: String?
    var cpus = 4
    var memory: UInt64 = 8192
    var width = 1920
    var height = 1200
    var title = "macOS"
    var share: (path: String, writable: Bool)?
    var usbImage: String?
    var network = true
    var audio = true
    var microphone = false
    var fullscreen = false

    var auxiliary: URL { URL(fileURLWithPath: disk + ".aux") }
    var hardware: URL { URL(fileURLWithPath: disk + ".hardware") }
    var identifier: URL { URL(fileURLWithPath: disk + ".machine") }
    /// Written last by an install, so a half-made machine is installed again.
    var installed: Bool { FileManager.default.fileExists(atPath: hardware.path) }

    init(_ arguments: [String]) {
        var rest = arguments[...]
        guard let disk = rest.popFirst() else { fail(usage) }
        self.disk = disk
        while let option = rest.popFirst() {
            func value() -> String {
                guard let next = rest.popFirst() else { fail("\(option) needs a value") }
                return next
            }
            switch option {
            case "--install": install = value()
            case "--cpus": cpus = Int(value()) ?? cpus
            case "--mem": memory = UInt64(value()) ?? memory
            case "--screen":
                let size = value().split(separator: "x").compactMap { Int($0) }
                if size.count == 2 { (width, height) = (size[0], size[1]) }
            case "--title": title = value()
            case "--share": share = (value(), true)
            case "--share-ro": share = (value(), false)
            case "--usb-image": usbImage = value()
            case "--no-net": network = false
            case "--no-audio": audio = false
            case "--microphone": microphone = true
            case "--fullscreen": fullscreen = true
            default: fail("\(option) is not an option")
            }
        }
    }
}

/// The machine described by the options, on the given model of Mac.
func configuration(_ options: Options, _ platform: VZMacPlatformConfiguration) throws -> VZVirtualMachineConfiguration {
    let config = VZVirtualMachineConfiguration()
    config.platform = platform
    config.bootLoader = VZMacOSBootLoader()
    config.cpuCount = min(max(options.cpus, VZVirtualMachineConfiguration.minimumAllowedCPUCount),
                          VZVirtualMachineConfiguration.maximumAllowedCPUCount)
    config.memorySize = min(max(options.memory << 20, VZVirtualMachineConfiguration.minimumAllowedMemorySize),
                            VZVirtualMachineConfiguration.maximumAllowedMemorySize)

    let graphics = VZMacGraphicsDeviceConfiguration()
    graphics.displays = [VZMacGraphicsDisplayConfiguration(
        widthInPixels: options.width, heightInPixels: options.height, pixelsPerInch: 220)]
    config.graphicsDevices = [graphics]

    let disk = try VZDiskImageStorageDeviceAttachment(
        url: URL(fileURLWithPath: options.disk), readOnly: false, cachingMode: .automatic, synchronizationMode: .full)
    config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
    if let image = options.usbImage {
        let attachment = try VZDiskImageStorageDeviceAttachment(url: URL(fileURLWithPath: image), readOnly: true)
        config.usbControllers = [VZXHCIControllerConfiguration()]
        config.storageDevices.append(VZUSBMassStorageDeviceConfiguration(attachment: attachment))
    }

    if options.network {
        let network = VZVirtioNetworkDeviceConfiguration()
        network.attachment = VZNATNetworkDeviceAttachment()
        config.networkDevices = [network]
    }
    // A trackpad for macOS versions that know it, with gestures; a plain pointer for those that do not.
    config.pointingDevices = [VZMacTrackpadConfiguration(), VZUSBScreenCoordinatePointingDeviceConfiguration()]
    config.keyboards = [VZMacKeyboardConfiguration(), VZUSBKeyboardConfiguration()]
    config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]

    if options.audio {
        let sound = VZVirtioSoundDeviceConfiguration()
        let output = VZVirtioSoundDeviceOutputStreamConfiguration()
        output.sink = VZHostAudioOutputStreamSink()
        sound.streams = [output]
        if options.microphone {
            let input = VZVirtioSoundDeviceInputStreamConfiguration()
            input.source = VZHostAudioInputStreamSource()
            sound.streams.append(input)
        }
        config.audioDevices = [sound]
    }
    if let share = options.share {
        // This tag is the one macOS mounts by itself, under "My Shared Files".
        let device = VZVirtioFileSystemDeviceConfiguration(tag: VZVirtioFileSystemDeviceConfiguration.macOSGuestAutomountTag)
        device.share = VZSingleDirectoryShare(directory: VZSharedDirectory(
            url: URL(fileURLWithPath: share.path), readOnly: !share.writable))
        config.directorySharingDevices = [device]
    }
    try config.validate()
    return config
}

/// What a restore image asks of the Mac it installs on.
func requirements(_ image: VZMacOSRestoreImage) -> VZMacOSConfigurationRequirements {
    guard let wanted = image.mostFeaturefulSupportedConfiguration, wanted.hardwareModel.isSupported else {
        fail("This Mac cannot run that version of macOS.")
    }
    return wanted
}

final class Machine: NSObject, NSApplicationDelegate, NSWindowDelegate, VZVirtualMachineDelegate {
    var options: Options
    var vm: VZVirtualMachine?
    var window: NSWindow?
    var installer: VZMacOSInstaller?
    var progress: Timer?
    var installing = false
    var signals: [DispatchSourceSignal] = []

    init(_ options: Options) { self.options = options }

    func applicationDidFinishLaunching(_ notification: Notification) {
        listen()
        if options.installed {
            start()
        } else if let image = options.install {
            install(URL(fileURLWithPath: image))
        } else {
            fail("This machine has no macOS yet. Give it a restore image (.ipsw) as its installer.")
        }
    }

    /// The app, or a terminal, asks for the machine to be shut down or cut off.
    private func listen() {
        for number in [SIGINT, SIGTERM] {
            signal(number, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
            source.setEventHandler { [weak self] in self?.shutDown() }
            source.resume()
            signals.append(source)
        }
        // The same keys as notvm's own console: Ctrl-A p presses the power button, Ctrl-A x cuts the power.
        FileHandle.standardInput.readabilityHandler = { [weak self] input in
            let data = input.availableData
            if data.isEmpty {
                input.readabilityHandler = nil
                return
            }
            let keys = String(decoding: data, as: UTF8.self)
            DispatchQueue.main.async {
                if keys.contains("\u{1}x") { exit(0) }
                if keys.contains("\u{1}p") { self?.shutDown() }
            }
        }
    }

    func shutDown() {
        // Nothing to ask while macOS is not running yet; an interrupted install starts over.
        guard !installing, let vm, vm.canRequestStop else { exit(0) }
        do {
            try vm.requestStop()
        } catch {
            say("macOS did not take the request to shut down: \(error.localizedDescription)")
        }
    }

    private func machine(_ platform: VZMacPlatformConfiguration) -> VZVirtualMachine {
        do {
            let vm = VZVirtualMachine(configuration: try configuration(options, platform))
            vm.delegate = self
            self.vm = vm
            show(vm)
            return vm
        } catch {
            fail(error.localizedDescription)
        }
    }

    private func start() {
        guard let data = try? Data(contentsOf: options.hardware),
              let model = VZMacHardwareModel(dataRepresentation: data),
              let number = try? Data(contentsOf: options.identifier),
              let identifier = VZMacMachineIdentifier(dataRepresentation: number) else {
            fail("The files beside the disk that say which Mac this is cannot be read.")
        }
        guard model.isSupported else { fail("This Mac cannot run the model of Mac this machine is.") }
        let platform = VZMacPlatformConfiguration()
        platform.hardwareModel = model
        platform.machineIdentifier = identifier
        platform.auxiliaryStorage = VZMacAuxiliaryStorage(url: options.auxiliary)
        machine(platform).start { result in
            if case .failure(let error) = result { fail(error.localizedDescription) }
            say("macOS is starting")
        }
    }

    private func install(_ image: URL) {
        installing = true
        say("reading \(image.lastPathComponent)")
        VZMacOSRestoreImage.load(from: image) { result in
            DispatchQueue.main.async {
                switch result {
                case .success(let found): self.install(found, from: image)
                case .failure(let error): fail("Cannot read the restore image: \(error.localizedDescription)")
                }
            }
        }
    }

    private func install(_ image: VZMacOSRestoreImage, from url: URL) {
        let wanted = requirements(image)
        options.cpus = max(options.cpus, wanted.minimumSupportedCPUCount)
        options.memory = max(options.memory, wanted.minimumSupportedMemorySize >> 20)
        let platform = VZMacPlatformConfiguration()
        platform.hardwareModel = wanted.hardwareModel
        platform.machineIdentifier = VZMacMachineIdentifier()
        do {
            platform.auxiliaryStorage = try VZMacAuxiliaryStorage(
                creatingStorageAt: options.auxiliary, hardwareModel: wanted.hardwareModel, options: [.allowOverwrite])
            try platform.machineIdentifier.dataRepresentation.write(to: options.identifier)
        } catch {
            fail("Cannot write beside the disk: \(error.localizedDescription)")
        }
        let installer = VZMacOSInstaller(virtualMachine: machine(platform), restoringFromImageAt: url)
        self.installer = installer
        var told = -1
        progress = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            let percent = Int(installer.progress.fractionCompleted * 100)
            guard percent != told else { return }
            told = percent
            say("installing macOS, \(percent)%")
            self?.window?.title = "\(self?.options.title ?? "macOS"): installing, \(percent)%"
        }
        installer.install { result in
            self.progress?.invalidate()
            if case .failure(let error) = result { fail("Installing failed: \(error.localizedDescription)") }
            do {
                try wanted.hardwareModel.dataRepresentation.write(to: self.options.hardware)
            } catch {
                fail("Cannot write beside the disk: \(error.localizedDescription)")
            }
            self.installing = false
            self.window?.title = self.options.title
            say("macOS is installed")
            // The installer leaves the machine off; a fresh one boots what it put on the disk.
            self.vm = nil
            self.installer = nil
            self.start()
        }
    }

    private func show(_ vm: VZVirtualMachine) {
        let view = (window?.contentView as? VZVirtualMachineView) ?? VZVirtualMachineView()
        view.virtualMachine = vm
        view.capturesSystemKeys = true
        view.automaticallyReconfiguresDisplay = true
        guard window == nil else { return }
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: Double(options.width) / scale, height: Double(options.height) / scale),
            styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        window.title = options.title
        window.contentView = view
        window.delegate = self
        window.collectionBehavior = .fullScreenPrimary
        window.center()
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(view)
        self.window = window
        NSApp.activate()
        if options.fullscreen { window.toggleFullScreen(nil) }
    }

    /// Closing the window shuts macOS down rather than cutting its power.
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        shutDown()
        return false
    }

    func guestDidStop(_ virtualMachine: VZVirtualMachine) { exit(0) }

    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        fail("macOS stopped: \(error.localizedDescription)")
    }
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard VZVirtualMachine.isSupported else { fail("This Mac does not support virtualization.") }

switch arguments.first {
case "latest":
    // The newest macOS that runs on this Mac: where Apple has it, and whether a machine for it can be made here.
    VZMacOSRestoreImage.fetchLatestSupported { result in
        DispatchQueue.main.async {
            guard case .success(let image) = result else {
                if case .failure(let error) = result { fail(error.localizedDescription) }
                exit(1)
            }
            let wanted = requirements(image)
            do {
                let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("notvm-mac-\(getpid())")
                try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
                defer { try? FileManager.default.removeItem(at: scratch) }
                var options = Options([scratch.appendingPathComponent("disk.img").path])
                options.cpus = max(options.cpus, wanted.minimumSupportedCPUCount)
                FileManager.default.createFile(atPath: options.disk, contents: nil)
                truncate(options.disk, 1 << 30)
                let platform = VZMacPlatformConfiguration()
                platform.hardwareModel = wanted.hardwareModel
                platform.auxiliaryStorage = try VZMacAuxiliaryStorage(
                    creatingStorageAt: options.auxiliary, hardwareModel: wanted.hardwareModel)
                _ = try configuration(options, platform)
            } catch {
                fail("A macOS machine cannot be made here: \(error.localizedDescription)")
            }
            let version = image.operatingSystemVersion
            print("\(version.majorVersion).\(version.minorVersion).\(version.patchVersion) \(image.url.absoluteString)")
            exit(0)
        }
    }
    dispatchMain()
case "run":
    let options = Options(Array(arguments.dropFirst()))
    // Held for as long as the machine runs, so that nothing else takes the disk, and the app can see it is taken.
    let held = open(options.disk, O_RDONLY)
    if held < 0 { fail("The disk \(options.disk) is not there.") }
    if flock(held, LOCK_EX | LOCK_NB) != 0 { fail("The disk is in use: the machine is already running.") }
    let application = NSApplication.shared
    let machine = Machine(options)
    application.setActivationPolicy(.regular)
    application.delegate = machine
    application.run()
default:
    print(usage)
    exit(2)
}
