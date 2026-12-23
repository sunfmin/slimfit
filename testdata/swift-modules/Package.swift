// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "Modules",
    targets: [
        .target(name: "A"), .target(name: "B"),
        .testTarget(name: "ATests", dependencies: ["A"]), .testTarget(name: "BTests", dependencies: ["B"]),
    ]
)
