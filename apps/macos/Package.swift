// swift-tools-version: 5.10
// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import PackageDescription

let package = Package(
    name: "TVMate",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .executable(name: "TVMate", targets: ["TVMate"])
    ],
    targets: [
        .target(
            name: "CTVMate",
            path: "Sources/CTVMate",
            publicHeadersPath: "include"
        ),
        .executableTarget(
            name: "TVMate",
            dependencies: ["CTVMate"],
            path: "Sources/TVMate",
            linkerSettings: [
                .unsafeFlags(["-L../../target/macos-universal/release", "-ltvmate_ffi"]),
                .linkedLibrary("sqlite3"),
                .linkedLibrary("z"),
                .linkedFramework("AppKit"),
                .linkedFramework("SwiftUI"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("AVKit"),
                .linkedFramework("CoreMedia"),
                .linkedFramework("CoreVideo"),
                .linkedFramework("Metal"),
                .linkedFramework("QuartzCore"),
                .linkedFramework("VideoToolbox"),
                .linkedFramework("AudioToolbox")
            ]
        )
    ]
)
