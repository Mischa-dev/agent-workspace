// swift-tools-version: 5.9
import PackageDescription

// Compile the playground's state and fixtures unmodified, without SwiftUI or an Apple SDK.
let package = Package(
    name: "WorkspaceCore",
    targets: [
        .target(name: "WorkspaceCore", path: "Workspace.swiftpm/Sources/Core"),
        .testTarget(name: "WorkspaceCoreTests", dependencies: ["WorkspaceCore"]),
    ]
)
