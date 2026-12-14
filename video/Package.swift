// swift-tools-version: 6.0
// The notvm film: every frame is a pure function of time, composited with Metal and streamed to ffmpeg.
import PackageDescription

let package = Package(
  name: "NotvmFilm",
  platforms: [.macOS("26.0")],
  targets: [
    .executableTarget(
      name: "NotvmFilm",
      swiftSettings: [.swiftLanguageMode(.v5), .unsafeFlags(["-Ounchecked", "-wmo"])]
    )
  ]
)
