#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Cross-compiles libferrite_ffi.so (Rust + bundled SQLite FTS5 + NDK libz) across Android ABIs
# (arm64-v8a, armeabi-v7a, x86_64) and builds signed, R8-optimized per-ABI + Universal APKs in dist/:
#   - dist/Ferrite-<ver>-android-arm64-v8a.apk
#   - dist/Ferrite-<ver>-android-armeabi-v7a.apk
#   - dist/Ferrite-<ver>-android-x86_64.apk
#   - dist/Ferrite-<ver>-android-universal.apk

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${FERRITE_VERSION:-0.3.0}"
ENABLE_VVC=0
ENABLE_PATENT_HDR=0
for arg in "$@"; do
    case "$arg" in
        --enable-vvc) ENABLE_VVC=1 ;;
        --enable-patent-hdr) ENABLE_PATENT_HDR=1 ;;
        *)
            echo "Unknown option: $arg (supported: --enable-vvc --enable-patent-hdr)" >&2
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

NDK_HOME="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [[ -z "$NDK_HOME" ]]; then
    echo "ERROR: Set ANDROID_NDK_HOME to your Android NDK r26+ directory." >&2
    exit 1
fi

HOST_TAG="linux-x86_64"
if [[ "$(uname -s)" == "Darwin" ]]; then
    HOST_TAG="darwin-x86_64"
    if [[ -d "$NDK_HOME/toolchains/llvm/prebuilt/darwin-arm64" ]]; then
        HOST_TAG="darwin-arm64"
    fi
fi

TOOLCHAIN="$NDK_HOME/toolchains/llvm/prebuilt/$HOST_TAG/bin"
API_LEVEL="${ANDROID_API_LEVEL:-26}"

build_android_abi() {
    local rust_target="$1"
    local android_abi="$2"
    local clang_triple="$3"

    echo "==> Cross-compiling ferrite-ffi for $android_abi ($rust_target)..."
    rustup target add "$rust_target"

    local cc_bin="$TOOLCHAIN/${clang_triple}${API_LEVEL}-clang"
    local ar_bin="$TOOLCHAIN/llvm-ar"
    local out_jni_dir="$ROOT_DIR/apps/android/app/src/main/jniLibs/$android_abi"
    mkdir -p "$out_jni_dir"

    local extra_rustflags=""
    if [[ -n "${SQLITE_AMALGAMATION_DIR:-}" && -f "$SQLITE_AMALGAMATION_DIR/sqlite3.c" ]]; then
        local sq_build="$ROOT_DIR/target/android-sqlite/$android_abi"
        mkdir -p "$sq_build"
        "$cc_bin" -O3 -fPIC \
            -DSQLITE_ENABLE_FTS5 \
            -DSQLITE_THREADSAFE=2 \
            -DSQLITE_DEFAULT_WAL_SYNCHRONOUS=1 \
            -c "$SQLITE_AMALGAMATION_DIR/sqlite3.c" \
            -o "$sq_build/sqlite3.o"
        "$ar_bin" rcs "$sq_build/libsqlite3.a" "$sq_build/sqlite3.o"
        extra_rustflags="-L native=$sq_build -l static=sqlite3"
    fi

    local env_target_upper
    env_target_upper="$(echo "$rust_target" | tr '[:lower:]-' '[:upper:]_')"

    env "CARGO_TARGET_${env_target_upper}_LINKER=$cc_bin" \
        "RUSTFLAGS=${RUSTFLAGS:-} $extra_rustflags" \
        cargo build --release -p ferrite-ffi --target "$rust_target" ${CARGO_FEATURE_ARGS[@]+"${CARGO_FEATURE_ARGS[@]}"}

    cp "$ROOT_DIR/target/$rust_target/release/libferrite_ffi.so" "$out_jni_dir/libferrite_ffi.so"
    "$TOOLCHAIN/llvm-strip" --strip-unneeded "$out_jni_dir/libferrite_ffi.so"
}

build_android_abi "aarch64-linux-android"   "arm64-v8a"   "aarch64-linux-android"
build_android_abi "armv7-linux-androideabi" "armeabi-v7a" "armv7a-linux-androideabi"
build_android_abi "x86_64-linux-android"    "x86_64"      "x86_64-linux-android"

echo "==> Native JNI libraries staged in apps/android/app/src/main/jniLibs/"

if [[ "${SKIP_GRADLE:-0}" != "1" ]]; then
    DIST_DIR="$ROOT_DIR/dist"
    mkdir -p "$DIST_DIR"
    cd "$ROOT_DIR/apps/android"
    if [[ -x "./gradlew" ]]; then
        ./gradlew assembleRelease
    elif command -v gradle >/dev/null 2>&1; then
        gradle assembleRelease
    else
        echo "ERROR: Gradle not found in PATH." >&2
        exit 1
    fi

    APK_OUT_DIR="$ROOT_DIR/apps/android/app/build/outputs/apk/release"
    for abi in arm64-v8a armeabi-v7a x86_64 universal; do
        src_apk="$(find "$APK_OUT_DIR" -maxdepth 1 -name "*${abi}*.apk" | head -n 1)"
        if [[ -n "$src_apk" && -f "$src_apk" ]]; then
            cp "$src_apk" "$DIST_DIR/Ferrite-${VERSION}-android-${abi}.apk"
            echo "==> Built Android APK ($abi): $DIST_DIR/Ferrite-${VERSION}-android-${abi}.apk"
        fi
    done
fi
