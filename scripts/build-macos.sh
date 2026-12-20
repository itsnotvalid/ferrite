#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Builds TVMate.app (and optionally TVMate.dmg) on macOS 14+.
# Usage:
#   ./scripts/build-macos.sh                 # Fast native-arch release build -> build/TVMate.app
#   ./scripts/build-macos.sh --universal     # Universal (arm64 + x86_64) -> build/TVMate.app
#   ./scripts/build-macos.sh --universal --dmg

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

UNIVERSAL=0
BUILD_DMG=0

for arg in "$@"; do
    case "$arg" in
        --universal) UNIVERSAL=1 ;;
        --dmg) BUILD_DMG=1 ;;
        *)
            echo "Unknown option: $arg" >&2
            echo "Usage: $0 [--universal] [--dmg]" >&2
            exit 1
            ;;
    esac
done

UNIV_LIB_DIR="$ROOT_DIR/target/macos-universal/release"
mkdir -p "$UNIV_LIB_DIR"

if [[ "$UNIVERSAL" -eq 1 ]]; then
    echo "==> Building Rust core (Universal: aarch64-apple-darwin + x86_64-apple-darwin)..."
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --release -p tvmate-ffi --target aarch64-apple-darwin
    cargo build --release -p tvmate-ffi --target x86_64-apple-darwin
    lipo -create \
        "$ROOT_DIR/target/aarch64-apple-darwin/release/libtvmate_ffi.a" \
        "$ROOT_DIR/target/x86_64-apple-darwin/release/libtvmate_ffi.a" \
        -output "$UNIV_LIB_DIR/libtvmate_ffi.a"

    echo "==> Building SwiftUI macOS frontend (Universal)..."
    swift build -c release --package-path "$ROOT_DIR/apps/macos" --arch arm64 --arch x86_64
    SWIFT_BIN="$ROOT_DIR/apps/macos/.build/apple/Products/Release/TVMate"
else
    echo "==> Building Rust core (Host macOS architecture)..."
    cargo build --release -p tvmate-ffi
    cp "$ROOT_DIR/target/release/libtvmate_ffi.a" "$UNIV_LIB_DIR/libtvmate_ffi.a"

    echo "==> Building SwiftUI macOS frontend..."
    swift build -c release --package-path "$ROOT_DIR/apps/macos"
    SWIFT_BIN="$(swift build -c release --package-path "$ROOT_DIR/apps/macos" --show-bin-path)/TVMate"
fi

APP_DIR="$ROOT_DIR/build/TVMate.app"
echo "==> Packaging $APP_DIR..."
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$SWIFT_BIN" "$APP_DIR/Contents/MacOS/TVMate"
chmod +x "$APP_DIR/Contents/MacOS/TVMate"
cp "$ROOT_DIR/apps/macos/Info.plist" "$APP_DIR/Contents/Info.plist"
printf "APPL????" > "$APP_DIR/Contents/PkgInfo"

codesign --force --deep --sign - "$APP_DIR"
echo "==> Built: $APP_DIR"

if [[ "$BUILD_DMG" -eq 1 ]]; then
    DMG_PATH="$ROOT_DIR/build/TVMate.dmg"
    rm -f "$DMG_PATH"
    echo "==> Creating $DMG_PATH..."
    hdiutil create -volname "TVMate" -srcfolder "$APP_DIR" -ov -format UDZO "$DMG_PATH"
    echo "==> Built DMG: $DMG_PATH"
fi
