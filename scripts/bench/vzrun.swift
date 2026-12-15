// The baseline for the benchmark: boot a Linux kernel with Apple's Virtualization.framework, serial console on the
// terminal. Usage: vzrun <Image> <initramfs> <disk> <cpus> <MiB> [<shared folder>]
// With a shared folder (mounted in the guest as `mount -t virtiofs host /mnt`) it also gives the guest a 1280x720
// virtio-gpu display adapter, for the graphics benchmark: Virtualization.framework offers Linux guests 2D only.
import Foundation
import Virtualization

let arguments = CommandLine.arguments
guard arguments.count == 6 || arguments.count == 7, let cpus = Int(arguments[4]), let megabytes = UInt64(arguments[5]) else {
    fputs("usage: vzrun <Image> <initramfs> <disk> <cpus> <MiB> [<shared folder>]\n", stderr)
    exit(2)
}

// Keys go to the guest as they are typed.
var settings = termios()
if tcgetattr(0, &settings) == 0 {
    cfmakeraw(&settings)
    tcsetattr(0, TCSANOW, &settings)
}

final class Stopped: NSObject, VZVirtualMachineDelegate {
    func guestDidStop(_ virtualMachine: VZVirtualMachine) { exit(0) }
    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        fputs("vzrun: \(error.localizedDescription)\r\n", stderr)
        exit(1)
    }
}

do {
    let configuration = VZVirtualMachineConfiguration()
    let loader = VZLinuxBootLoader(kernelURL: URL(fileURLWithPath: arguments[1]))
    loader.initialRamdiskURL = URL(fileURLWithPath: arguments[2])
    loader.commandLine = "console=hvc0 root=/dev/nvme0n1p2 rw"
    configuration.bootLoader = loader
    configuration.cpuCount = cpus
    configuration.memorySize = megabytes << 20
    let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
    serial.attachment = VZFileHandleSerialPortAttachment(
        fileHandleForReading: .standardInput, fileHandleForWriting: .standardOutput)
    configuration.serialPorts = [serial]
    // Cached by the Mac and flushed with fsync when the guest asks, which is the nearest to what notvm does.
    let disk = try VZDiskImageStorageDeviceAttachment(
        url: URL(fileURLWithPath: arguments[3]), readOnly: false, cachingMode: .cached, synchronizationMode: .fsync)
    configuration.storageDevices = [VZNVMExpressControllerDeviceConfiguration(attachment: disk)]
    configuration.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
    if arguments.count == 7 {
        let folder = VZVirtioFileSystemDeviceConfiguration(tag: "host")
        folder.share = VZSingleDirectoryShare(
            directory: VZSharedDirectory(url: URL(fileURLWithPath: arguments[6]), readOnly: true))
        configuration.directorySharingDevices = [folder]
        let graphics = VZVirtioGraphicsDeviceConfiguration()
        graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(widthInPixels: 1280, heightInPixels: 720)]
        configuration.graphicsDevices = [graphics]
    }
    try configuration.validate()

    let machine = VZVirtualMachine(configuration: configuration)
    let delegate = Stopped()
    machine.delegate = delegate
    machine.start { result in
        if case .failure(let error) = result {
            fputs("vzrun: \(error.localizedDescription)\r\n", stderr)
            exit(1)
        }
    }
    RunLoop.main.run()
} catch {
    fputs("vzrun: \(error.localizedDescription)\r\n", stderr)
    exit(1)
}
