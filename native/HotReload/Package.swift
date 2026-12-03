// swift-tools-version:5.9
// Dev-only: builds InjectionLite (MIT) as one dylib that run.sh injects into a dev build.
import PackageDescription

let package = Package(
    name: "HotReload",
    platforms: [.macOS(.v14)],
    products: [.library(name: "HotReload", type: .dynamic, targets: ["HotReload"])],
    dependencies: [
        .package(url: "https://github.com/johnno1962/InjectionLite", revision: "a74f69ece85789c565760a8fca2d6eb8bea57eda"),
    ],
    targets: [
        .target(name: "HotReload", dependencies: [.product(name: "InjectionLite", package: "InjectionLite")]),
    ]
)
