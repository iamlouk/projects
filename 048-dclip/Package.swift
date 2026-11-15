// swift-tools-version: 6.4

import PackageDescription

let package = Package(
    name: "dclip",
    dependencies: [
        .package(url: "https://github.com/jpsim/Yams.git", from: "6.2.2"),
    ],
    targets: [
        .executableTarget(
            name: "dclip",
            dependencies: [
                .product(name: "Yams", package: "Yams"),
            ],
            path: "Sources",
            swiftSettings: [
                .enableUpcomingFeature("ApproachableConcurrency"),
            ],
        ),
        .testTarget(
            name: "dclipTests",
            dependencies: ["dclip"],
            path: "Tests",
            swiftSettings: [
                .enableUpcomingFeature("ApproachableConcurrency"),
                // HACK (CLT-only): without Xcode the driver does not find the
                // swift-testing macro plugin; also makes this package
                // non-embeddable as a dependency due to unsafeFlags.
                .unsafeFlags(["-plugin-path", "/Library/Developer/CommandLineTools/usr/lib/swift/host/plugins/testing"]),
            ],
        ),
    ]
)
