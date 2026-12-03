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
            linkerSettings: [
                .linkedLibrary("AppleArchive", .when(platforms: [.macOS])),
                .unsafeFlags(["-Xlinker", "-dead_strip", "-Xlinker", "-no_exported_symbols"], .when(platforms: [.macOS]))
            ] + [
                "AppKit", "ApplicationServices", "Carbon", "ColorSync", "CoreAudio", "IOKit", "QuartzCore", "Network", "SystemConfiguration"
            ].map { .linkedFramework($0, .when(platforms: [.macOS])) }
        ),
    ],
    swiftLanguageModes: [.v6]
)
