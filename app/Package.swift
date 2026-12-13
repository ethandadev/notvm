// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Notvm",
    platforms: [.macOS(.v26)],
    targets: [
        .executableTarget(name: "Notvm", path: "Sources/Notvm"),
        // macOS machines, run by Apple's Virtualization framework in a process of their own.
        .executableTarget(name: "notvm-mac", path: "Sources/NotvmMac"),
        .testTarget(name: "NotvmTests", dependencies: ["Notvm"], path: "Tests/NotvmTests"),
    ],
    swiftLanguageModes: [.v5]
)
