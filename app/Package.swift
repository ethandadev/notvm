// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Notvm",
    platforms: [.macOS(.v26)],
    targets: [
        .executableTarget(name: "Notvm", path: "Sources/Notvm")
    ],
    swiftLanguageModes: [.v5]
)
