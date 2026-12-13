// swift-tools-version:5.9
import PackageDescription

// The package outside the root, by path: SwiftPM names it `lib`, its directory.
let package = Package(
    name: "App",
    dependencies: [.package(path: "../lib")],
    targets: [
        .target(name: "App", dependencies: [.product(name: "Lib", package: "lib")]),
        .testTarget(name: "AppTests", dependencies: ["App"]),
    ]
)
