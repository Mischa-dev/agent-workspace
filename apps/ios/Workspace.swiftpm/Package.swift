// swift-tools-version: 5.9
import PackageDescription
import AppleProductTypes

let package = Package(
    name: "Workspace",
    platforms: [.iOS("17.0")],
    products: [
        .iOSApplication(
            name: "Workspace",
            targets: ["AppModule"],
            bundleIdentifier: "example.workspace.offline",
            displayVersion: "0.1",
            bundleVersion: "1",
            appIcon: .placeholder(icon: .pencil),
            accentColor: .presetColor(.indigo),
            supportedDeviceFamilies: [.pad, .phone],
            supportedInterfaceOrientations: [
                .portrait, .landscapeRight, .landscapeLeft,
                .portraitUpsideDown(.when(deviceFamilies: [.pad])),
            ]
        )
    ],
    targets: [.executableTarget(name: "AppModule", path: "Sources")]
)
