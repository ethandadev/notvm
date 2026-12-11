// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Notvm",
    platforms: [.macOS(.v26)],
    targets: [
        .executableTarget(name: "Notvm", path: "Sources/Notvm"),
        .testTarget(name: "NotvmTests", dependencies: ["Notvm"], path: "Tests/NotvmTests"),
    ],
    swiftLanguageModes: [.v5]
)
