// swift-tools-version: 6.0

import PackageDescription

let package = Package(
    name: "IslandcastFacade",
    platforms: [.macOS(.v14)],
    targets: [
        .systemLibrary(name: "CIslandcast", path: "include"),
        .testTarget(
            name: "FacadeTests",
            dependencies: ["CIslandcast"],
            path: "swift-tests",
            swiftSettings: [.unsafeFlags(["-strict-concurrency=complete"])],
            linkerSettings: [.linkedLibrary("AppleArchive", .when(platforms: [.macOS]))]
        ),
    ],
    swiftLanguageModes: [.v6]
)
