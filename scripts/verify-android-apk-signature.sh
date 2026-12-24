#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Verifies cryptographic APK signatures using Android SDK apksigner.
# Rejects unsigned APKs and (by default) Android Debug certificates.

set -euo pipefail

ALLOW_DEBUG=0
CHECK_ONLY=0
APKS=()
APK_COUNT=0

for arg in "$@"; do
    case "$arg" in
        --allow-debug) ALLOW_DEBUG=1 ;;
        --check) CHECK_ONLY=1 ;;
        -h|--help)
            echo "Usage: $0 [--allow-debug] <apk> [apk...] | $0 --check" >&2
            exit 0
            ;;
        -*)
            echo "ERROR: Unknown option: $arg" >&2
            exit 1
            ;;
        *)
            APKS+=("$arg")
            APK_COUNT=$((APK_COUNT + 1))
            ;;
    esac
done

if [[ "$APK_COUNT" -eq 0 && "$CHECK_ONLY" -eq 0 ]]; then
    echo "ERROR: Provide at least one APK path to verify." >&2
    exit 1
fi

# Looks on PATH, then in the SDK from ANDROID_HOME/ANDROID_SDK_ROOT, Android Studio's
# apps/android/local.properties sdk.dir, or the SDK containing ANDROID_NDK_HOME (<sdk>/ndk/<version>).
find_apksigner() {
    if command -v apksigner >/dev/null 2>&1; then
        command -v apksigner
        return 0
    fi
    local root_dir local_props ndk_home sdk_root found
    local sdk_roots=("${ANDROID_HOME:-}" "${ANDROID_SDK_ROOT:-}")
    root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
    local_props="$root_dir/apps/android/local.properties"
    if [[ -f "$local_props" ]]; then
        sdk_roots+=("$(sed -n 's/^sdk\.dir=//p' "$local_props" | tail -n 1 | sed 's/\\\(.\)/\1/g')")
    fi
    ndk_home="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
    if [[ -n "$ndk_home" ]]; then
        sdk_roots+=("$(dirname "$(dirname "$ndk_home")")")
    fi
    for sdk_root in "${sdk_roots[@]}"; do
        [[ -n "$sdk_root" && -d "$sdk_root/build-tools" ]] || continue
        found="$(ls -1 "$sdk_root"/build-tools/*/apksigner 2>/dev/null | sort -V | tail -n 1 || true)"
        if [[ -n "$found" && -x "$found" ]]; then
            echo "$found"
            return 0
        fi
    done
    return 1
}

APKSIGNER_BIN="$(find_apksigner || true)"
if [[ -z "$APKSIGNER_BIN" || ! -x "$APKSIGNER_BIN" ]]; then
    echo "ERROR: apksigner not found on PATH, in ANDROID_HOME/ANDROID_SDK_ROOT, apps/android/local.properties sdk.dir, or the SDK containing ANDROID_NDK_HOME." >&2
    exit 1
fi

if [[ "$CHECK_ONLY" -eq 1 ]]; then
    echo "$APKSIGNER_BIN"
    exit 0
fi

for apk in "${APKS[@]}"; do
    if [[ ! -f "$apk" ]]; then
        echo "ERROR: APK file not found: $apk" >&2
        exit 1
    fi
    base_name="$(basename "$apk")"

    if ! cert_output="$("$APKSIGNER_BIN" verify --print-certs "$apk" 2>&1)"; then
        echo "ERROR: APK signature verification failed for $apk:" >&2
        echo "$cert_output" >&2
        exit 1
    fi

    if ! grep -qE '^Signer #[0-9]+ certificate DN:' <<<"$cert_output"; then
        echo "ERROR: APK $apk did not report a verified signer certificate." >&2
        exit 1
    fi

    if [[ "$ALLOW_DEBUG" -eq 0 ]] && grep -qE '^Signer #[0-9]+ certificate DN:.*CN=Android Debug(,|$)' <<<"$cert_output"; then
        echo "ERROR: $apk is signed with an Android Debug certificate; release APKs require a release keystore." >&2
        exit 1
    fi

    if [[ "$ALLOW_DEBUG" -eq 1 ]]; then
        echo "==> Verified Android APK signature (debug allowed): $base_name"
    else
        echo "==> Verified release Android APK signature: $base_name"
    fi
done
