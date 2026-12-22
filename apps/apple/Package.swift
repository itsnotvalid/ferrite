// swift-tools-version: 5.10
// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import PackageDescription

let package = Package(
    name: "Ferrite",
    platforms: [
        .macOS(.v14),
        .iOS(.v17),
        .tvOS(.v17)
    ],
    products: [
        .library(name: "FerriteKit", targets: ["Ferrite"]),
        .executable(name: "Ferrite", targets: ["FerriteAppMain"])
    ],
    targets: [
        .target(
            name: "CFerrite",
            path: "Sources/CFerrite",
            publicHeadersPath: "include"
        ),
        .target(
            name: "Ferrite",
            dependencies: ["CFerrite"],
            path: "Sources/Ferrite",
            linkerSettings: [
                .unsafeFlags(
                    ["-L../../target/apple-universal/release", "-lferrite_ffi"],
                    .when(platforms: [.macOS])
                ),
                .linkedLibrary("sqlite3"),
                .linkedLibrary("z"),
                .linkedFramework("AppKit", .when(platforms: [.macOS])),
                .linkedFramework("UIKit", .when(platforms: [.iOS, .tvOS])),
                .linkedFramework("SwiftUI"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("AVKit"),
                .linkedFramework("CoreMedia"),
                .linkedFramework("CoreVideo"),
                .linkedFramework("Metal"),
                .linkedFramework("Network"),
                .linkedFramework("QuartzCore"),
                .linkedFramework("VideoToolbox"),
                .linkedFramework("AudioToolbox")
            ]
        ),
        .executableTarget(
            name: "FerriteAppMain",
            dependencies: ["Ferrite"],
            path: "Sources/FerriteAppMain"
        ),
        .testTarget(
            name: "FerriteSecurityTests",
            dependencies: ["Ferrite"],
            path: "Tests/FerriteSecurityTests"
        )
    ]
)
