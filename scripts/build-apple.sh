#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Builds standard Apple distributions for Ferrite:
#   - macOS 14+ Standard Disk Images (with AppIcon.icns & /Applications drop link):
#       dist/Ferrite-<ver>-macos-arm64.dmg       (Apple Silicon M1/M2/M3/M4)
#       dist/Ferrite-<ver>-macos-x86_64.dmg      (Intel Mac)
#       dist/Ferrite-<ver>-macos-universal.dmg   (Universal2 arm64 + x86_64)
#   - Multi-Platform XCFramework:
#       dist/Ferrite-<ver>-FerriteFFI.xcframework.zip
#   - iOS/iPadOS 17+ & Apple TV (tvOS 17+) Unsigned Sideloadable .ipa Packages (with --ipa):
#       dist/Ferrite-<ver>-ios-arm64.ipa
#       dist/Ferrite-<ver>-tvos-arm64.ipa

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${FERRITE_VERSION:-0.3.0}"
UNIVERSAL=0
BUILD_DMG=0
ALL_MACOS_DMGS=0
BUILD_XCFRAMEWORK=0
BUILD_IPA=0
ENABLE_VVC=0
ENABLE_PATENT_HDR=0

for arg in "$@"; do
    case "$arg" in
        --universal) UNIVERSAL=1 ;;
        --dmg) BUILD_DMG=1 ;;
        --all-macos-dmgs) ALL_MACOS_DMGS=1 ;;
        --xcframework) BUILD_XCFRAMEWORK=1 ;;
        --ipa) BUILD_IPA=1; BUILD_XCFRAMEWORK=1 ;;
        --enable-vvc) ENABLE_VVC=1 ;;
        --enable-patent-hdr) ENABLE_PATENT_HDR=1 ;;
        *)
            echo "Unknown option: $arg" >&2
            echo "Usage: $0 [--universal] [--dmg] [--all-macos-dmgs] [--xcframework] [--ipa] [--enable-vvc] [--enable-patent-hdr]" >&2
            exit 1
            ;;
    esac
done

FEATURES=()
[[ "$ENABLE_VVC" -eq 1 ]] && FEATURES+=("vvc")
[[ "$ENABLE_PATENT_HDR" -eq 1 ]] && FEATURES+=("patent-hdr")
CARGO_FEATURE_ARGS=()
if [[ "${#FEATURES[@]}" -gt 0 ]]; then
    IFS=,; FEATURE_LIST="${FEATURES[*]}"; unset IFS
    CARGO_FEATURE_ARGS+=(--features "$FEATURE_LIST")
fi

UNIV_LIB_DIR="$ROOT_DIR/target/apple-universal/release"
DIST_DIR="$ROOT_DIR/dist"
mkdir -p "$UNIV_LIB_DIR" "$ROOT_DIR/build" "$DIST_DIR"

generate_macos_icns() {
    local icns_out="$1"
    if [[ -f "$icns_out" ]]; then
        return
    fi
    local work_dir="$ROOT_DIR/build/icon_work"
    local iconset="$work_dir/AppIcon.iconset"
    rm -rf "$work_dir"
    mkdir -p "$iconset"

    swift - "$work_dir/master_1024.png" <<'SWIFT'
import AppKit
import CoreGraphics
import Foundation

let outPath = CommandLine.arguments[1]
let size = 1024
let cs = CGColorSpaceCreateDeviceRGB()
let ctx = CGContext(
    data: nil,
    width: size,
    height: size,
    bitsPerComponent: 8,
    bytesPerRow: 0,
    space: cs,
    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
)!

let bgRect = CGRect(x: 56, y: 56, width: 912, height: 912)
let bgPath = CGPath(roundedRect: bgRect, cornerWidth: 210, cornerHeight: 210, transform: nil)
ctx.addPath(bgPath)
ctx.setFillColor(red: 0.043, green: 0.063, blue: 0.114, alpha: 1.0)
ctx.fillPath()

ctx.addPath(bgPath)
ctx.setStrokeColor(red: 0.145, green: 0.20, blue: 0.31, alpha: 1.0)
ctx.setLineWidth(20)
ctx.strokePath()

ctx.setFillColor(red: 0.145, green: 0.388, blue: 0.922, alpha: 1.0)
ctx.fill(CGRect(x: 260, y: 244, width: 124, height: 536))
ctx.fill(CGRect(x: 260, y: 664, width: 344, height: 116))
ctx.fill(CGRect(x: 260, y: 458, width: 292, height: 108))

ctx.setFillColor(red: 0.220, green: 0.741, blue: 0.973, alpha: 1.0)
ctx.beginPath()
ctx.move(to: CGPoint(x: 616, y: 340))
ctx.addLine(to: CGPoint(x: 816, y: 484))
ctx.addLine(to: CGPoint(x: 616, y: 628))
ctx.closePath()
ctx.fillPath()

let cgImg = ctx.makeImage()!
let rep = NSBitmapImageRep(cgImage: cgImg)
let png = rep.representation(using: .png, properties: [:])!
try! png.write(to: URL(fileURLWithPath: outPath))
SWIFT

    for pt in 16 32 128 256 512; do
        local px2=$((pt * 2))
        sips -z "$pt"  "$pt"  "$work_dir/master_1024.png" --out "$iconset/icon_${pt}x${pt}.png" >/dev/null
        sips -z "$px2" "$px2" "$work_dir/master_1024.png" --out "$iconset/icon_${pt}x${pt}@2x.png" >/dev/null
    done
    iconutil -c icns "$iconset" -o "$icns_out"
}

package_macos_app_and_dmg() {
    local bin_path="$1"
    local arch_tag="$2"
    local emit_dmg="$3"
    local icns_file="$ROOT_DIR/build/AppIcon.icns"
    generate_macos_icns "$icns_file"

    local stage_root="$ROOT_DIR/build/macos-$arch_tag"
    local app_dir="$stage_root/Ferrite.app"
    rm -rf "$stage_root"
    mkdir -p "$app_dir/Contents/MacOS" "$app_dir/Contents/Resources"

    cp "$bin_path" "$app_dir/Contents/MacOS/Ferrite"
    chmod +x "$app_dir/Contents/MacOS/Ferrite"
    cp "$ROOT_DIR/apps/apple/Info.plist" "$app_dir/Contents/Info.plist"
    plutil -lint "$app_dir/Contents/Info.plist"
    python3 - "$app_dir/Contents/Info.plist" <<'PY'
import plistlib, sys
with open(sys.argv[1], "rb") as f:
    pl = plistlib.load(f)
ats = pl.get("NSAppTransportSecurity", {})
assert ats.get("NSAllowsArbitraryLoads") is True, f"NSAllowsArbitraryLoads not true: {ats}"
forbidden = {"NSAllowsLocalNetworking", "NSAllowsArbitraryLoadsForMedia", "NSAllowsArbitraryLoadsInMedia", "NSAllowsArbitraryLoadsInWebContent"}
overlap = forbidden.intersection(ats.keys())
assert not overlap, f"Conflicting ATS sibling keys disable NSAllowsArbitraryLoads on macOS 10.12+/iOS 10+: {overlap}"
PY
    cp "$icns_file" "$app_dir/Contents/Resources/AppIcon.icns"
    printf "APPL????" > "$app_dir/Contents/PkgInfo"

    if [[ -n "${APPLE_SIGN_IDENTITY:-}" ]]; then
        codesign --force --deep --options runtime --timestamp --sign "$APPLE_SIGN_IDENTITY" "$app_dir"
    else
        echo "==> APPLE_SIGN_IDENTITY not set; applying ad-hoc dev signature"
        codesign --force --deep --sign - "$app_dir"
    fi
    rm -rf "$ROOT_DIR/build/Ferrite.app"
    cp -R "$app_dir" "$ROOT_DIR/build/Ferrite.app"

    if [[ "$emit_dmg" -eq 1 ]]; then
        ln -sf /Applications "$stage_root/Applications"
        local dmg_out="$DIST_DIR/Ferrite-${VERSION}-macos-${arch_tag}.dmg"
        rm -f "$dmg_out"
        hdiutil create -volname "Ferrite" -srcfolder "$stage_root" -ov -format UDZO "$dmg_out"
        echo "==> Built macOS DMG ($arch_tag): $dmg_out"
    fi
}

build_universal_rust_macos_lib() {
    echo "==> Building Rust core for macOS (aarch64-apple-darwin + x86_64-apple-darwin)..."
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --release -p ferrite-ffi --target aarch64-apple-darwin ${CARGO_FEATURE_ARGS[@]+"${CARGO_FEATURE_ARGS[@]}"}
    cargo build --release -p ferrite-ffi --target x86_64-apple-darwin ${CARGO_FEATURE_ARGS[@]+"${CARGO_FEATURE_ARGS[@]}"}
    lipo -create \
        "$ROOT_DIR/target/aarch64-apple-darwin/release/libferrite_ffi.a" \
        "$ROOT_DIR/target/x86_64-apple-darwin/release/libferrite_ffi.a" \
        -output "$UNIV_LIB_DIR/libferrite_ffi.a"
}

# 1. Build macOS arm64, x86_64, and Universal DMGs first via SwiftPM
if [[ "$ALL_MACOS_DMGS" -eq 1 ]]; then
    build_universal_rust_macos_lib

    echo "==> Building macOS arm64 SwiftUI binary..."
    swift build -c release --package-path "$ROOT_DIR/apps/apple" --product Ferrite --arch arm64
    ARM_BIN="$(swift build -c release --package-path "$ROOT_DIR/apps/apple" --arch arm64 --show-bin-path)/Ferrite"
    package_macos_app_and_dmg "$ARM_BIN" "arm64" 1

    echo "==> Building macOS x86_64 SwiftUI binary..."
    swift build -c release --package-path "$ROOT_DIR/apps/apple" --product Ferrite --arch x86_64
    X64_BIN="$(swift build -c release --package-path "$ROOT_DIR/apps/apple" --arch x86_64 --show-bin-path)/Ferrite"
    package_macos_app_and_dmg "$X64_BIN" "x86_64" 1

    echo "==> Building macOS Universal (arm64 + x86_64) SwiftUI binary..."
    lipo -create "$ARM_BIN" "$X64_BIN" -output "$ROOT_DIR/build/Ferrite-universal-bin"
    package_macos_app_and_dmg "$ROOT_DIR/build/Ferrite-universal-bin" "universal" 1
elif [[ "$UNIVERSAL" -eq 1 ]]; then
    build_universal_rust_macos_lib
    swift build -c release --package-path "$ROOT_DIR/apps/apple" --product Ferrite --arch arm64 --arch x86_64
    SWIFT_BIN="$ROOT_DIR/apps/apple/.build/apple/Products/Release/Ferrite"
    package_macos_app_and_dmg "$SWIFT_BIN" "universal" "$BUILD_DMG"
elif [[ "$BUILD_XCFRAMEWORK" -eq 0 ]]; then
    cargo build --release -p ferrite-ffi ${CARGO_FEATURE_ARGS[@]+"${CARGO_FEATURE_ARGS[@]}"}
    cp "$ROOT_DIR/target/release/libferrite_ffi.a" "$UNIV_LIB_DIR/libferrite_ffi.a"
    swift build -c release --package-path "$ROOT_DIR/apps/apple" --product Ferrite
    SWIFT_BIN="$(swift build -c release --package-path "$ROOT_DIR/apps/apple" --show-bin-path)/Ferrite"
    HOST_ARCH="$(uname -m)"
    package_macos_app_and_dmg "$SWIFT_BIN" "$HOST_ARCH" "$BUILD_DMG"
fi

# 2. Build Multi-Platform FerriteFFI.xcframework & Sideloadable iOS / tvOS .ipa Packages
if [[ "$BUILD_XCFRAMEWORK" -eq 1 ]]; then
    if [[ ! -f "$UNIV_LIB_DIR/libferrite_ffi.a" ]]; then
        build_universal_rust_macos_lib
    fi
    echo "==> Building iOS/iPadOS slices for FerriteFFI.xcframework..."
    rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
    for tgt in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios; do
        cargo build --release -p ferrite-ffi --target "$tgt" ${CARGO_FEATURE_ARGS[@]+"${CARGO_FEATURE_ARGS[@]}"}
    done

    IOS_SIM_DIR="$ROOT_DIR/target/ios-sim-universal/release"
    mkdir -p "$IOS_SIM_DIR"
    lipo -create \
        "$ROOT_DIR/target/aarch64-apple-ios-sim/release/libferrite_ffi.a" \
        "$ROOT_DIR/target/x86_64-apple-ios/release/libferrite_ffi.a" \
        -output "$IOS_SIM_DIR/libferrite_ffi.a"

    # Stage header-only directory WITHOUT module.modulemap for xcframework so Clang never sees
    # duplicate `module CFerrite` definitions alongside SWIFT_INCLUDE_PATHS!
    XCF_HDR_DIR="$ROOT_DIR/build/xcf-headers"
    rm -rf "$XCF_HDR_DIR"
    mkdir -p "$XCF_HDR_DIR"
    cp "$ROOT_DIR/crates/ferrite-ffi/include/ferrite.h" "$XCF_HDR_DIR/ferrite.h"

    XCF_ARGS=(
        -library "$UNIV_LIB_DIR/libferrite_ffi.a" -headers "$XCF_HDR_DIR"
        -library "$ROOT_DIR/target/aarch64-apple-ios/release/libferrite_ffi.a" -headers "$XCF_HDR_DIR"
        -library "$IOS_SIM_DIR/libferrite_ffi.a" -headers "$XCF_HDR_DIR"
    )

    HAS_TVOS_SLICE=0
    if rustup toolchain list | grep -q nightly; then
        echo "==> Nightly Rust detected: building Apple TV slices (aarch64-apple-tvos + aarch64-apple-tvos-sim)..."
        if cargo +nightly build -Z build-std=std,panic_abort --release -p ferrite-ffi --target aarch64-apple-tvos ${CARGO_FEATURE_ARGS[@]+"${CARGO_FEATURE_ARGS[@]}"} && \
           cargo +nightly build -Z build-std=std,panic_abort --release -p ferrite-ffi --target aarch64-apple-tvos-sim ${CARGO_FEATURE_ARGS[@]+"${CARGO_FEATURE_ARGS[@]}"}; then
            HAS_TVOS_SLICE=1
            XCF_ARGS+=(
                -library "$ROOT_DIR/target/aarch64-apple-tvos/release/libferrite_ffi.a" -headers "$XCF_HDR_DIR"
                -library "$ROOT_DIR/target/aarch64-apple-tvos-sim/release/libferrite_ffi.a" -headers "$XCF_HDR_DIR"
            )
        fi
    fi

    rm -rf "$ROOT_DIR/build/FerriteFFI.xcframework"
    xcodebuild -create-xcframework "${XCF_ARGS[@]}" -output "$ROOT_DIR/build/FerriteFFI.xcframework"
    ditto -c -k --sequesterRsrc --keepParent \
        "$ROOT_DIR/build/FerriteFFI.xcframework" \
        "$DIST_DIR/Ferrite-${VERSION}-FerriteFFI.xcframework.zip"
    echo "==> Built XCFramework: $DIST_DIR/Ferrite-${VERSION}-FerriteFFI.xcframework.zip"

    if [[ "$BUILD_IPA" -eq 1 ]]; then
        if ! command -v xcodegen >/dev/null 2>&1; then
            echo "==> Installing xcodegen via Homebrew..."
            brew install xcodegen
        fi
        mkdir -p "$ROOT_DIR/apps/apple/build-plists"
        (cd "$ROOT_DIR/apps/apple" && xcodegen generate)

        echo "==> Building unsigned sideloadable iOS/iPadOS .ipa (arm64)..."
        xcodebuild -project "$ROOT_DIR/apps/apple/Ferrite.xcodeproj" \
            -scheme Ferrite-iOS \
            -sdk iphoneos \
            -destination 'generic/platform=iOS' \
            -configuration Release \
            -derivedDataPath "$ROOT_DIR/build/DerivedData-iOS" \
            ARCHS=arm64 ONLY_ACTIVE_ARCH=NO \
            CODE_SIGN_IDENTITY="" CODE_SIGNING_REQUIRED=NO CODE_SIGNING_ALLOWED=NO \
            build
        rm -rf "$ROOT_DIR/build/ipa-ios"
        mkdir -p "$ROOT_DIR/build/ipa-ios/Payload"
        cp -R "$ROOT_DIR/build/DerivedData-iOS/Build/Products/Release-iphoneos/Ferrite.app" "$ROOT_DIR/build/ipa-ios/Payload/"
        (cd "$ROOT_DIR/build/ipa-ios" && zip -qry "$DIST_DIR/Ferrite-${VERSION}-ios-arm64.ipa" Payload)
        echo "==> Built iOS IPA: $DIST_DIR/Ferrite-${VERSION}-ios-arm64.ipa"

        if [[ "$HAS_TVOS_SLICE" -eq 1 ]]; then
            echo "==> Building unsigned sideloadable Apple TV tvOS .ipa (arm64)..."
            xcodebuild -project "$ROOT_DIR/apps/apple/Ferrite.xcodeproj" \
                -scheme Ferrite-tvOS \
                -sdk appletvos \
                -destination 'generic/platform=tvOS' \
                -configuration Release \
                -derivedDataPath "$ROOT_DIR/build/DerivedData-tvOS" \
                ARCHS=arm64 ONLY_ACTIVE_ARCH=NO \
                CODE_SIGN_IDENTITY="" CODE_SIGNING_REQUIRED=NO CODE_SIGNING_ALLOWED=NO \
                build
            rm -rf "$ROOT_DIR/build/ipa-tvos"
            mkdir -p "$ROOT_DIR/build/ipa-tvos/Payload"
            cp -R "$ROOT_DIR/build/DerivedData-tvOS/Build/Products/Release-appletvos/Ferrite.app" "$ROOT_DIR/build/ipa-tvos/Payload/"
            (cd "$ROOT_DIR/build/ipa-tvos" && zip -qry "$DIST_DIR/Ferrite-${VERSION}-tvos-arm64.ipa" Payload)
            echo "==> Built tvOS IPA: $DIST_DIR/Ferrite-${VERSION}-tvos-arm64.ipa"
        fi
    fi
fi
