import Foundation
import Testing

@testable import Notvm

/// Machines that between them turn on everything `notvm` and `notvm-mac` are told of by the app.
private func fixtures() -> [Machine] {
    func machine(_ number: Int, _ name: String, _ system: Machine.System, _ set: (inout Machine) -> Void = { _ in }) -> Machine {
        var machine = Machine(name: name, system: system, disk: "/fixture/\(number).img")
        machine.id = UUID(uuidString: "00000000-0000-0000-0000-00000000000\(number)")!
        (machine.cpus, machine.memoryGB) = (4, 8)
        // Its own, so that nothing saved for the whole app on this Mac is read.
        machine.immersion = ImmersiveChoices()
        set(&machine)
        return machine
    }
    return [
        machine(1, "Plain Linux", .linux),
        machine(2, "Busy Linux", .linux) {
            ($0.installer, $0.secondDisk, $0.share) = ("/fixture/a.iso", "/fixture/data.ndisk", "/fixture/it's shared")
            ($0.shareWritable, $0.helper, $0.printing, $0.printingOpens) = (true, true, true, true)
            ($0.graphics, $0.acceleration, $0.vulkan, $0.returnMemory) = (true, true, true, true)
            ($0.touchpad, $0.fullScreen, $0.immersive, $0.setupScreen) = (true, true, true, false)
            ($0.microphone, $0.camera, $0.background, $0.cores, $0.batterySaver) = (true, true, true, .efficiency, true)
            ($0.downloadLimit, $0.uploadLimit) = (10, 5)
            $0.immersion = ImmersiveChoices(display: "Studio Display", fillNotch: true)
        },
        machine(3, "Windows", .windows) {
            ($0.captureMouse, $0.stealth, $0.armProcessorID) = (true, true, true)
            $0.identity = Identity(model: Model.all.first { $0.preset != nil }?.id)
        },
        machine(4, "Custom", .custom) {
            $0.hardware = Machine.Hardware(network: .usb, secureBoot: true, tpm: false, usb: false)
            ($0.sound, $0.share) = (false, "/fixture/share")
        },
        machine(5, "Developer", .linux) {
            ($0.offline, $0.disposable, $0.secondDisk) = (true, true, "/fixture/data.ndisk")
            $0.advanced.forward = "2222:22, 8080:80"
            ($0.advanced.capture, $0.advanced.timings, $0.advanced.debugLog) = (true, true, true)
            ($0.advanced.mac, $0.advanced.usbDevice) = ("02:00:00:00:00:01", "1050:0407")
            ($0.advanced.profile, $0.advanced.options) = ("/fixture/own.profile", "--no-audio  --extra")
            ($0.advanced.sandbox, $0.advanced.startDate) = (false, Date(timeIntervalSince1970: 1_000_000_000))
            $0.advanced.clockFrozen = true
            $0.names.maker = "Maker"
        },
        machine(6, "Mac", .macos) {
            ($0.installer, $0.share) = ("/fixture/restore.ipsw", "/fixture/share")
            ($0.fullScreen, $0.offline, $0.microphone) = (true, true, true)
        },
    ]
}

/// Saved from `Library` before its code was moved apart into several files.
private let saved: [String] = [
    #"$ROOT/target/release/notvm --firmware $ROOT/artifacts/notvm-efi.fd --disk /fixture/1.img --cpus 4 --mem 8192 --screen 1920x1200 --window --title 'Plain Linux' --no-serial-console --sandbox --gpu"#,
    #"NOTVM_3D=1 NOTVM_VULKAN=1 $ROOT/target/release/notvm --firmware $ROOT/artifacts/notvm-efi.fd --disk /fixture/2.img --cpus 4 --mem 8192 --screen 1920x1200 --window --title 'Busy Linux' --no-serial-console --pointer touchpad --no-setup-screen --fullscreen --immersive --immersive-display 'Studio Display' --fill-notch --gpu --net-down 10 --net-up 5 --background --cores efficiency --battery-saver --microphone --camera --balloon --usb-image /fixture/a.iso --second-disk /fixture/data.ndisk --web-share '/fixture/it'\''s shared' --share '/fixture/it'\''s shared' --helper --printing --print-open"#,
    #"$ROOT/target/release/notvm --firmware $ROOT/artifacts/notvm-efi.fd --disk /fixture/3.img --cpus 4 --mem 8192 --screen 1920x1200 --window --title Windows --no-serial-console --sandbox --pointer mouse --secure-boot --nic usb --local-clock --no-usb-display --stealth --profile $LIBRARY/00000000-0000-0000-0000-000000000003.profile --midr profile"#,
    #"$ROOT/target/release/notvm --firmware $ROOT/artifacts/notvm-efi.fd --disk /fixture/4.img --cpus 4 --mem 8192 --screen 1920x1200 --window --title Custom --no-serial-console --sandbox --gpu --no-net --secure-boot --no-tpm --no-usb --no-audio --share-ro /fixture/share"#,
    #"$ROOT/target/release/notvm --firmware $ROOT/artifacts/notvm-efi.fd --disk /fixture/5.img --cpus 4 --mem 8192 --screen 1920x1200 --window --title Developer --no-serial-console --no-sandbox --gpu --no-net --disposable --forward 2222:22 --forward 8080:80 --pcap $LIBRARY/00000000-0000-0000-0000-000000000005.pcap --timings --verbose --mac 02:00:00:00:00:01 --clock 2001-09-09T01:46:40Z --clock-run frozen --profile $LIBRARY/00000000-0000-0000-0000-000000000005.profile --profile /fixture/own.profile --usb 1050:0407 --no-audio --extra"#,
    #"$ROOT/target/release/notvm-mac run /fixture/6.img --cpus 4 --mem 8192 --screen 1920x1200 --title Mac --install /fixture/restore.ipsw --fullscreen --share-ro /fixture/share --no-net --microphone"#,
]

/// What Start would run for each, as Copy Command says it. The folders differ from run to run and the screen's
/// density from Mac to Mac, so both are taken out.
@MainActor @Test func theArgumentsOfAListOfMachinesAreAsTheyWere() throws {
    try #require(!UserDefaults.standard.bool(forKey: Settings.debugLog))
    try #require(!UserDefaults.standard.bool(forKey: Immersion.commandAsControl))
    let keep = try Keep("arguments")
    let lines = fixtures().map { machine in
        keep.library.commandLine(machine)
            .replacingOccurrences(of: keep.library.folder.path, with: "$LIBRARY")
            .replacingOccurrences(of: keep.library.root.path, with: "$ROOT")
            .replacing(#/ --dpi [0-9]+/#, with: "")
    }
    #expect(lines == saved)
    if lines != saved { for line in lines { print("    #\"\(line)\"#,") } }
}

@MainActor @Test func theVirtIOCardIsAskedForOnlyOfAMachineThatDoesNotHide() {
    var machine = Machine(name: "Small", system: .custom, disk: "/fixture/7.img")
    machine.hardware.network = .virtio
    func arguments() -> String { machine.arguments(firmware: "f", capture: "c").joined(separator: " ") }
    #expect(arguments().contains("--nic virtio"))
    machine.stealth = true
    #expect(!arguments().contains("virtio"))
}
