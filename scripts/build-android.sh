#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Cross-compiles libferrite_ffi.so (Rust + bundled SQLite FTS5 + NDK libz) across Android ABIs
# (arm64-v8a, armeabi-v7a, x86_64) and builds R8-optimized per-ABI + Universal APKs in dist/:
#   Release-signed (FERRITE_RELEASE_KEYSTORE configured):
#     - dist/Ferrite-<ver>-android-<abi>.apk (verified with apksigner)
#   Explicit debug-signed (FERRITE_ALLOW_DEBUG_RELEASE_SIGNING=true, disallowed with --require-signed):
#     - dist/Ferrite-<ver>-android-<abi>-debug-signed.apk
#   Unsigned (default when no signing config is supplied):
#     - dist/Ferrite-<ver>-android-<abi>-unsigned.apk
#
# SKIP_GRADLE=1 stops after staging the JNI libraries. SKIP_NATIVE=1 reuses already staged
# libraries and only runs Gradle, so signing credentials can be withheld from the Rust build.
# A relative FERRITE_RELEASE_KEYSTORE is resolved from the current directory, falling back to
# apps/android/app (where Gradle resolves it when run directly).

set -euo pipefail

CALLER_PWD="$PWD"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if [[ -n "${FERRITE_RELEASE_KEYSTORE:-}" && "${FERRITE_RELEASE_KEYSTORE}" != /* ]]; then
    if [[ ! -f "$CALLER_PWD/$FERRITE_RELEASE_KEYSTORE" && -f "$ROOT_DIR/apps/android/app/$FERRITE_RELEASE_KEYSTORE" ]]; then
        FERRITE_RELEASE_KEYSTORE="$ROOT_DIR/apps/android/app/$FERRITE_RELEASE_KEYSTORE"
    else
        FERRITE_RELEASE_KEYSTORE="$CALLER_PWD/$FERRITE_RELEASE_KEYSTORE"
    fi
    export FERRITE_RELEASE_KEYSTORE
fi

VERSION="${FERRITE_VERSION:-0.3.0}"
ENABLE_VVC=0
ENABLE_PATENT_HDR=0
REQUIRE_SIGNED=0
for arg in "$@"; do
    case "$arg" in
        --enable-vvc) ENABLE_VVC=1 ;;
        --enable-patent-hdr) ENABLE_PATENT_HDR=1 ;;
        --require-signed) REQUIRE_SIGNED=1 ;;
        *)
            echo "Unknown option: $arg (supported: --enable-vvc --enable-patent-hdr --require-signed)" >&2
            exit 1
            ;;
    esac
done

SIGNING_MODE="unsigned"
if [[ -n "${FERRITE_RELEASE_KEYSTORE:-}" ]]; then
    SIGNING_MODE="release"
elif [[ "${FERRITE_ALLOW_DEBUG_RELEASE_SIGNING:-}" == "true" ]]; then
    SIGNING_MODE="debug"
fi

if [[ "$REQUIRE_SIGNED" -eq 1 && "$SIGNING_MODE" != "release" ]]; then
    echo "ERROR: Signed release APKs are required (--require-signed), but FERRITE_RELEASE_KEYSTORE is not configured." >&2
    if [[ "${FERRITE_ALLOW_DEBUG_RELEASE_SIGNING:-}" == "true" ]]; then
        echo "ERROR: FERRITE_ALLOW_DEBUG_RELEASE_SIGNING=true is not permitted when --require-signed is set." >&2
    fi
    exit 1
fi

# Gradle repeats these checks; doing them here fails before the multi-minute native build.
if [[ "$SIGNING_MODE" == "release" ]]; then
    if [[ ! -f "${FERRITE_RELEASE_KEYSTORE}" || ! -s "${FERRITE_RELEASE_KEYSTORE}" ]]; then
        echo "ERROR: FERRITE_RELEASE_KEYSTORE must point to an existing non-empty file: ${FERRITE_RELEASE_KEYSTORE}" >&2
        exit 1
    fi
    ks_store_pw="${FERRITE_RELEASE_STORE_PASSWORD:-}"
    ks_alias="${FERRITE_RELEASE_KEY_ALIAS:-}"
    ks_key_pw="${FERRITE_RELEASE_KEY_PASSWORD:-}"
    if [[ -z "${ks_store_pw//[[:space:]]/}" || -z "${ks_alias//[[:space:]]/}" || -z "${ks_key_pw//[[:space:]]/}" ]]; then
        echo "ERROR: Release signing requires non-blank FERRITE_RELEASE_STORE_PASSWORD, FERRITE_RELEASE_KEY_ALIAS, and FERRITE_RELEASE_KEY_PASSWORD." >&2
        exit 1
    fi
fi

if [[ "$SIGNING_MODE" != "unsigned" && "${SKIP_GRADLE:-0}" != "1" ]]; then
    bash "$ROOT_DIR/scripts/verify-android-apk-signature.sh" --check >/dev/null
fi

ABIS=(arm64-v8a armeabi-v7a x86_64 universal)
JNI_DIR="$ROOT_DIR/apps/android/app/src/main/jniLibs"

FEATURES=()
[[ "$ENABLE_VVC" -eq 1 ]] && FEATURES+=("vvc")
[[ "$ENABLE_PATENT_HDR" -eq 1 ]] && FEATURES+=("patent-hdr")
CARGO_FEATURE_ARGS=()
if [[ "${#FEATURES[@]}" -gt 0 ]]; then
    IFS=,; FEATURE_LIST="${FEATURES[*]}"; unset IFS
    CARGO_FEATURE_ARGS+=(--features "$FEATURE_LIST")
fi

if [[ "${SKIP_NATIVE:-0}" == "1" ]]; then
    for abi in "${ABIS[@]:0:3}"; do
        if [[ ! -f "$JNI_DIR/$abi/libferrite_ffi.so" ]]; then
            echo "ERROR: SKIP_NATIVE=1 but $JNI_DIR/$abi/libferrite_ffi.so is missing; run with SKIP_GRADLE=1 first." >&2
            exit 1
        fi
    done
fi

NDK_HOME="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [[ -z "$NDK_HOME" && "${SKIP_NATIVE:-0}" != "1" ]]; then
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
    local out_jni_dir="$JNI_DIR/$android_abi"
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

if [[ "${SKIP_NATIVE:-0}" != "1" ]]; then
    build_android_abi "aarch64-linux-android"   "arm64-v8a"   "aarch64-linux-android"
    build_android_abi "armv7-linux-androideabi" "armeabi-v7a" "armv7a-linux-androideabi"
    build_android_abi "x86_64-linux-android"    "x86_64"      "x86_64-linux-android"

    echo "==> Native JNI libraries staged in apps/android/app/src/main/jniLibs/"
fi

if [[ "${SKIP_GRADLE:-0}" != "1" ]]; then
    DIST_DIR="$ROOT_DIR/dist"
    APK_OUT_DIR="$ROOT_DIR/apps/android/app/build/outputs/apk/release"
    mkdir -p "$DIST_DIR"
    rm -f "$DIST_DIR"/Ferrite-"${VERSION}"-android-*.apk
    rm -f "$APK_OUT_DIR"/*.apk

    cd "$ROOT_DIR/apps/android"
    if [[ -x "./gradlew" ]]; then
        ./gradlew assembleRelease
    elif command -v gradle >/dev/null 2>&1; then
        gradle assembleRelease
    else
        echo "ERROR: Gradle not found in PATH." >&2
        exit 1
    fi

    SRC_APKS=()
    DST_APKS=()
    for abi in "${ABIS[@]}"; do
        case "$SIGNING_MODE" in
            release)
                src_apk="$APK_OUT_DIR/app-${abi}-release.apk"
                dst_apk="$DIST_DIR/Ferrite-${VERSION}-android-${abi}.apk"
                ;;
            debug)
                src_apk="$APK_OUT_DIR/app-${abi}-release.apk"
                dst_apk="$DIST_DIR/Ferrite-${VERSION}-android-${abi}-debug-signed.apk"
                ;;
            unsigned)
                src_apk="$APK_OUT_DIR/app-${abi}-release-unsigned.apk"
                dst_apk="$DIST_DIR/Ferrite-${VERSION}-android-${abi}-unsigned.apk"
                ;;
        esac
        if [[ ! -f "$src_apk" ]]; then
            echo "ERROR: Expected Gradle APK not found for ABI $abi ($SIGNING_MODE): $src_apk" >&2
            exit 1
        fi
        SRC_APKS+=("$src_apk")
        DST_APKS+=("$dst_apk")
    done

    case "$SIGNING_MODE" in
        release)
            bash "$ROOT_DIR/scripts/verify-android-apk-signature.sh" "${SRC_APKS[@]}"
            ;;
        debug)
            bash "$ROOT_DIR/scripts/verify-android-apk-signature.sh" --allow-debug "${SRC_APKS[@]}"
            echo "WARNING: Android APKs were signed with the debug keystore (local testing only; not suitable for release)." >&2
            ;;
        unsigned)
            echo "NOTE: Android APKs are unsigned (*-unsigned.apk) and cannot be installed on Android until signed with a release keystore." >&2
            ;;
    esac

    for i in "${!ABIS[@]}"; do
        cp "${SRC_APKS[$i]}" "${DST_APKS[$i]}"
        echo "==> Built Android APK (${ABIS[$i]}, $SIGNING_MODE): ${DST_APKS[$i]}"
    done
fi
