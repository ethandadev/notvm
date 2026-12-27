// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Notvm",
    platforms: [.macOS(.v26)],
    // Loaded by `notvm` when the screen of a machine is first frozen (crates/notvm-display/src/live.rs).
    products: [.library(name: "NotvmLive", type: .dynamic, targets: ["NotvmLive"])],
    targets: [
        .executableTarget(name: "Notvm", path: "Sources/Notvm"),
        // macOS machines, run by Apple's Virtualization framework in a process of their own.
        .executableTarget(name: "notvm-mac", path: "Sources/NotvmMac"),
        .target(name: "NotvmLive", path: "Sources/NotvmLive"),
        .testTarget(name: "NotvmTests", dependencies: ["Notvm", "NotvmLive"], path: "Tests/NotvmTests"),
    ],
    swiftLanguageModes: [.v5]
)
