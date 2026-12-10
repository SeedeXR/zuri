// swift-tools-version: 5.9
// Zuri for Swift: iOS and macOS, over the runtime's C ABI (ZuriC.xcframework, built by
// scripts/build-apple.sh: not committed).
import PackageDescription

let package = Package(
    name: "Zuri",
    platforms: [.iOS(.v16), .macOS(.v13)],
    products: [.library(name: "Zuri", targets: ["Zuri"])],
    targets: [
        .binaryTarget(name: "ZuriC", path: "ZuriC.xcframework"),
        .target(name: "Zuri", dependencies: ["ZuriC"]),
        .testTarget(name: "ZuriTests", dependencies: ["Zuri"], resources: [.copy("Fixtures")]),
    ]
)
