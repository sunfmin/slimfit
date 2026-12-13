// swift-tools-version:5.9
import PackageDescription

// Sources/Shared is a link to ../../shared/Shared, outside the root.
let package = Package(
    name: "Linked",
    targets: [
        .target(name: "Shared"),
        .target(name: "Linked", dependencies: ["Shared"]),
        .testTarget(name: "LinkedTests", dependencies: ["Linked"]),
    ]
)
