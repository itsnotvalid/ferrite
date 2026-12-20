#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Builds the native Linux desktop client (`ferrite`) linking SQLite FTS5 + zlib at build time
# and binding GTK 4, GStreamer 1.0 (VA-API / NVDEC / V4L2), and libcurl at runtime.
#
# Usage:
#   ./scripts/build-linux.sh

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Building Ferrite Linux desktop client (release)..."
cargo build --release -p ferrite-linux

OUT_DIR="$ROOT_DIR/build/linux"
mkdir -p "$OUT_DIR"
cp "$ROOT_DIR/target/release/ferrite" "$OUT_DIR/ferrite"
cp "$ROOT_DIR/apps/linux/io.ngjames.ferrite.desktop" "$OUT_DIR/io.ngjames.ferrite.desktop"

echo "==> Verifying runtime GTK4 / GStreamer / libcurl linkage..."
"$OUT_DIR/ferrite" --check-runtime

echo "==> Built Linux desktop binary: $OUT_DIR/ferrite"
