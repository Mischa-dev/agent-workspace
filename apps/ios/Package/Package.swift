// swift-tools-version: 6.0
import PackageDescription

// All of the app but its entry point. It builds for the Mac too, only so that
// `swift build` and `swift test` check it in seconds without Xcode.
let package = Package(
    name: "Workspace",
    platforms: [.iOS(.v18), .macOS(.v15)],
    products: [.library(name: "Screens", targets: ["Screens"])],
    targets: [
        // What the app knows and does: the API, sign-in, live updates, sending.
        .target(name: "Core"),
        // What it shows.
        .target(name: "Screens", dependencies: ["Core"]),
        .testTarget(name: "CoreTests", dependencies: ["Core"]),
    ]
)
