#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Builds Ferrite across Apple platforms (macOS 14+, iOS/iPadOS 17+, and Apple TV tvOS 17+).
# Usage:
#   ./scripts/build-apple.sh                     # Fast host-arch macOS release -> build/Ferrite.app
#   ./scripts/build-apple.sh --universal --dmg   # Universal macOS (arm64 + x86_64) -> build/Ferrite.dmg
#   ./scripts/build-apple.sh --xcframework       # Builds build/FerriteFFI.xcframework (macOS + iOS + tvOS)

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

UNIVERSAL=0
BUILD_DMG=0
BUILD_XCFRAMEWORK=0

for arg in "$@"; do
    case "$arg" in
        --universal) UNIVERSAL=1 ;;
        --dmg) BUILD_DMG=1 ;;
        --xcframework) BUILD_XCFRAMEWORK=1 ;;
        *)
            echo "Unknown option: $arg" >&2
            echo "Usage: $0 [--universal] [--dmg] [--xcframework]" >&2
            exit 1
            ;;
    esac
done

UNIV_LIB_DIR="$ROOT_DIR/target/apple-universal/release"
mkdir -p "$UNIV_LIB_DIR" "$ROOT_DIR/build"

if [[ "$BUILD_XCFRAMEWORK" -eq 1 ]]; then
    echo "==> Building FerriteFFI.xcframework for macOS, iOS/iPadOS, and tvOS..."
    rustup target add \
        aarch64-apple-darwin \
        x86_64-apple-darwin \
        aarch64-apple-ios \
        aarch64-apple-ios-sim \
        x86_64-apple-ios

    for tgt in aarch64-apple-darwin x86_64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios; do
        cargo build --release -p ferrite-ffi --target "$tgt"
    done

    lipo -create \
        "$ROOT_DIR/target/aarch64-apple-darwin/release/libferrite_ffi.a" \
        "$ROOT_DIR/target/x86_64-apple-darwin/release/libferrite_ffi.a" \
        -output "$UNIV_LIB_DIR/libferrite_ffi.a"

    IOS_SIM_DIR="$ROOT_DIR/target/ios-sim-universal/release"
    mkdir -p "$IOS_SIM_DIR"
    lipo -create \
        "$ROOT_DIR/target/aarch64-apple-ios-sim/release/libferrite_ffi.a" \
        "$ROOT_DIR/target/x86_64-apple-ios/release/libferrite_ffi.a" \
        -output "$IOS_SIM_DIR/libferrite_ffi.a"

    XCF_ARGS=(
        -library "$UNIV_LIB_DIR/libferrite_ffi.a" -headers "$ROOT_DIR/crates/ferrite-ffi/include"
        -library "$ROOT_DIR/target/aarch64-apple-ios/release/libferrite_ffi.a" -headers "$ROOT_DIR/crates/ferrite-ffi/include"
        -library "$IOS_SIM_DIR/libferrite_ffi.a" -headers "$ROOT_DIR/crates/ferrite-ffi/include"
    )

    # Include Apple TV (tvOS) slices automatically when nightly rust-src is installed
    if rustup toolchain list | grep -q nightly; then
        echo "==> Nightly Rust detected: building tvOS slices (aarch64-apple-tvos + aarch64-apple-tvos-sim)..."
        cargo +nightly build -Z build-std=std,panic_abort --release -p ferrite-ffi --target aarch64-apple-tvos
        cargo +nightly build -Z build-std=std,panic_abort --release -p ferrite-ffi --target aarch64-apple-tvos-sim
        XCF_ARGS+=(
            -library "$ROOT_DIR/target/aarch64-apple-tvos/release/libferrite_ffi.a" -headers "$ROOT_DIR/crates/ferrite-ffi/include"
            -library "$ROOT_DIR/target/aarch64-apple-tvos-sim/release/libferrite_ffi.a" -headers "$ROOT_DIR/crates/ferrite-ffi/include"
        )
    fi

    rm -rf "$ROOT_DIR/build/FerriteFFI.xcframework"
    xcodebuild -create-xcframework "${XCF_ARGS[@]}" -output "$ROOT_DIR/build/FerriteFFI.xcframework"
    echo "==> Built: $ROOT_DIR/build/FerriteFFI.xcframework"
fi

if [[ "$UNIVERSAL" -eq 1 ]]; then
    echo "==> Building Rust core (Universal: aarch64-apple-darwin + x86_64-apple-darwin)..."
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --release -p ferrite-ffi --target aarch64-apple-darwin
    cargo build --release -p ferrite-ffi --target x86_64-apple-darwin
    lipo -create \
        "$ROOT_DIR/target/aarch64-apple-darwin/release/libferrite_ffi.a" \
        "$ROOT_DIR/target/x86_64-apple-darwin/release/libferrite_ffi.a" \
        -output "$UNIV_LIB_DIR/libferrite_ffi.a"

    echo "==> Building SwiftUI macOS frontend (Universal)..."
    swift build -c release --package-path "$ROOT_DIR/apps/apple" --product Ferrite --arch arm64 --arch x86_64
    SWIFT_BIN="$ROOT_DIR/apps/apple/.build/apple/Products/Release/Ferrite"
else
    echo "==> Building Rust core (Host macOS architecture)..."
    cargo build --release -p ferrite-ffi
    cp "$ROOT_DIR/target/release/libferrite_ffi.a" "$UNIV_LIB_DIR/libferrite_ffi.a"

    echo "==> Building SwiftUI macOS frontend..."
    swift build -c release --package-path "$ROOT_DIR/apps/apple" --product Ferrite
    SWIFT_BIN="$(swift build -c release --package-path "$ROOT_DIR/apps/apple" --show-bin-path)/Ferrite"
fi

APP_DIR="$ROOT_DIR/build/Ferrite.app"
echo "==> Packaging $APP_DIR..."
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$SWIFT_BIN" "$APP_DIR/Contents/MacOS/Ferrite"
chmod +x "$APP_DIR/Contents/MacOS/Ferrite"
cp "$ROOT_DIR/apps/apple/Info.plist" "$APP_DIR/Contents/Info.plist"
printf "APPL????" > "$APP_DIR/Contents/PkgInfo"

codesign --force --deep --sign - "$APP_DIR"
echo "==> Built: $APP_DIR"

if [[ "$BUILD_DMG" -eq 1 ]]; then
    DMG_PATH="$ROOT_DIR/build/Ferrite.dmg"
    rm -f "$DMG_PATH"
    echo "==> Creating $DMG_PATH..."
    hdiutil create -volname "Ferrite" -srcfolder "$APP_DIR" -ov -format UDZO "$DMG_PATH"
    echo "==> Built DMG: $DMG_PATH"
fi
