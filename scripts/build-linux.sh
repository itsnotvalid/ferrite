#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Builds Ferrite for Linux Desktop (x86_64 or arm64/aarch64) and optionally packages standard
# Linux desktop distributions in dist/:
#   - Debian / Ubuntu package : dist/ferrite_<ver>_<amd64|arm64>.deb
#   - Fedora / RHEL package   : dist/ferrite-<ver>-1.<x86_64|aarch64>.rpm  (when rpmbuild is installed)
#   - Universal AppImage      : dist/Ferrite-<ver>-linux-<x86_64|aarch64>.AppImage (when appimagetool is installed)
#   - Portable Tarball        : dist/Ferrite-<ver>-linux-<x86_64|arm64>.tar.gz
#
# Usage:
#   ./scripts/build-linux.sh
#   ./scripts/build-linux.sh --package

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${FERRITE_VERSION:-0.3.0}"
DO_PACKAGE=0
ENABLE_VVC=0
ENABLE_PATENT_HDR=0
for arg in "$@"; do
    case "$arg" in
        --package) DO_PACKAGE=1 ;;
        --enable-vvc) ENABLE_VVC=1 ;;
        --enable-patent-hdr) ENABLE_PATENT_HDR=1 ;;
        *)
            echo "Unknown option: $arg (supported: --package --enable-vvc --enable-patent-hdr)" >&2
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

UNAME_M="$(uname -m)"
case "$UNAME_M" in
    x86_64|amd64)
        ARCH_STD="x86_64"
        DEB_ARCH="amd64"
        RPM_ARCH="x86_64"
        APPIMAGE_ARCH="x86_64"
        ;;
    aarch64|arm64)
        ARCH_STD="arm64"
        DEB_ARCH="arm64"
        RPM_ARCH="aarch64"
        APPIMAGE_ARCH="aarch64"
        ;;
    *)
        ARCH_STD="$UNAME_M"
        DEB_ARCH="$UNAME_M"
        RPM_ARCH="$UNAME_M"
        APPIMAGE_ARCH="$UNAME_M"
        ;;
esac

echo "==> Building Ferrite Linux desktop client ($ARCH_STD, release${FEATURES:+ , features: ${FEATURES[*]}})..."
cargo build --release -p ferrite-linux "${CARGO_FEATURE_ARGS[@]}"
strip "$ROOT_DIR/target/release/ferrite" || true

OUT_DIR="$ROOT_DIR/build/linux-$ARCH_STD"
DIST_DIR="$ROOT_DIR/dist"
mkdir -p "$OUT_DIR" "$DIST_DIR"

cp "$ROOT_DIR/target/release/ferrite" "$OUT_DIR/ferrite"
cp "$ROOT_DIR/apps/linux/io.ngjames.ferrite.desktop" "$OUT_DIR/io.ngjames.ferrite.desktop"
cp "$ROOT_DIR/assets/icon/ferrite.svg" "$OUT_DIR/io.ngjames.ferrite.svg"

# Generate clean-room 256x256 PNG icon using Python stdlib (zlib + struct) — zero external dependencies!
python3 - "$OUT_DIR/io.ngjames.ferrite.png" <<'PY'
import struct, sys, zlib

W, H = 256, 256
rows = bytearray()
for y in range(H):
    rows.append(0)  # PNG filter type 0 (None)
    for x in range(W):
        # Rounded square [12..244], radius 54
        rx, ry, rw, rh, rad = 12, 12, 232, 232, 54
        if x < rx or y < ry or x >= rx + rw or y >= ry + rh:
            rows.extend((0, 0, 0, 0))
            continue
        cx = min(max(x, rx + rad), rx + rw - 1 - rad)
        cy = min(max(y, ry + rad), ry + rh - 1 - rad)
        if (x - cx) ** 2 + (y - cy) ** 2 > rad * rad:
            rows.extend((0, 0, 0, 0))
            continue

        r, g, b = 11, 16, 29
        if (70 <= x < 102 and 66 <= y < 190) or (70 <= x < 152 and 66 <= y < 94) or (70 <= x < 142 and 118 <= y < 145):
            r, g, b = 37, 99, 235
        elif 152 <= x <= 202 and 101 <= y <= 163:
            half_h = 31 - ((x - 152) * 31 // 50)
            if abs(y - 132) <= half_h:
                r, g, b = 56, 189, 248
        rows.extend((r, g, b, 255))

def chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(bytes(rows), 9))
    + chunk(b"IEND", b"")
)
with open(sys.argv[1], "wb") as f:
    f.write(png)
PY

echo "==> Verifying runtime GTK4 / GStreamer / libcurl linkage..."
"$OUT_DIR/ferrite" --check-runtime

if [[ "$DO_PACKAGE" -eq 1 ]]; then
    # 1. Portable .tar.gz archive
    TAR_STAGE="$ROOT_DIR/build/tar-stage-$ARCH_STD/Ferrite-${VERSION}-linux-${ARCH_STD}"
    rm -rf "$ROOT_DIR/build/tar-stage-$ARCH_STD"
    mkdir -p "$TAR_STAGE"
    cp "$OUT_DIR/ferrite" "$TAR_STAGE/ferrite"
    cp "$OUT_DIR/io.ngjames.ferrite.desktop" "$TAR_STAGE/"
    cp "$OUT_DIR/io.ngjames.ferrite.svg" "$TAR_STAGE/"
    cp "$OUT_DIR/io.ngjames.ferrite.png" "$TAR_STAGE/"
    cp "$ROOT_DIR/LICENSE" "$TAR_STAGE/LICENSE"
    cp "$ROOT_DIR/README.md" "$TAR_STAGE/README.md"
    TAR_OUT="$DIST_DIR/Ferrite-${VERSION}-linux-${ARCH_STD}.tar.gz"
    tar -C "$ROOT_DIR/build/tar-stage-$ARCH_STD" -czf "$TAR_OUT" "Ferrite-${VERSION}-linux-${ARCH_STD}"
    echo "==> Built Portable Tarball: $TAR_OUT"

    # 2. Debian / Ubuntu .deb package
    if command -v dpkg-deb >/dev/null 2>&1; then
        DEB_ROOT="$ROOT_DIR/build/deb-stage-$DEB_ARCH"
        rm -rf "$DEB_ROOT"
        mkdir -p \
            "$DEB_ROOT/DEBIAN" \
            "$DEB_ROOT/usr/bin" \
            "$DEB_ROOT/usr/share/applications" \
            "$DEB_ROOT/usr/share/icons/hicolor/scalable/apps" \
            "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps" \
            "$DEB_ROOT/usr/share/metainfo" \
            "$DEB_ROOT/usr/share/doc/ferrite"

        cp "$OUT_DIR/ferrite" "$DEB_ROOT/usr/bin/ferrite"
        chmod 0755 "$DEB_ROOT/usr/bin/ferrite"
        cp "$OUT_DIR/io.ngjames.ferrite.desktop" "$DEB_ROOT/usr/share/applications/"
        cp "$OUT_DIR/io.ngjames.ferrite.svg" "$DEB_ROOT/usr/share/icons/hicolor/scalable/apps/"
        cp "$OUT_DIR/io.ngjames.ferrite.png" "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps/"
        cp "$ROOT_DIR/apps/linux/io.ngjames.ferrite.metainfo.xml" "$DEB_ROOT/usr/share/metainfo/"
        cp "$ROOT_DIR/LICENSE" "$DEB_ROOT/usr/share/doc/ferrite/copyright"

        INSTALLED_KB="$(du -sk "$DEB_ROOT/usr" | awk '{print $1}')"
        cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: ferrite
Version: ${VERSION}
Section: video
Priority: optional
Architecture: ${DEB_ARCH}
Installed-Size: ${INSTALLED_KB}
Depends: libc6, libsqlite3-0, zlib1g, libgtk-4-1, libgstreamer1.0-0, libgstreamer-plugins-base1.0-0, libcurl4 | libcurl3t64-gnutls
Recommends: gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-libav, gstreamer1.0-vaapi
Maintainer: James Ng <ngjames@users.noreply.github.com>
Homepage: https://github.com/ngjames/ferrite
Description: Fast cross-platform universal media & IPTV player with Rust demuxer, HDR, IEC 61937 passthrough, subtitles, cast, and MCP server
 Ferrite is a clean-room universal media & IPTV player featuring SQLite FTS5 instant search,
 Xtream Codes and XMLTV EPG 6-mode catch-up support, MPEG-TS/HLS/FLV/RTP demuxing,
 H.264/HEVC/AV1 + HDR10/HDR10+/HLG/Dolby Vision P5/P8 (VVC & SL-HDR/Vivid opt-in),
 5.1/7.1 bed audio decoding + HDMI IEC 61937 bitstream passthrough (Atmos/DTS:X/AC-4),
 15 subtitle formats, AirPlay/DLNA/Google Cast, Dual-Stack IPv4/IPv6 + HTTP/SOCKS5 Smart
 Routing, an embedded 30-tool MCP server, and GStreamer/optional libmpv FFmpeg playback.
EOF
        DEB_OUT="$DIST_DIR/ferrite_${VERSION}_${DEB_ARCH}.deb"
        dpkg-deb --build --root-owner-group "$DEB_ROOT" "$DEB_OUT"
        echo "==> Built Debian Package: $DEB_OUT"
    fi

    # 3. Fedora / RHEL .rpm package (if rpmbuild is installed)
    if command -v rpmbuild >/dev/null 2>&1; then
        RPM_TOP="$ROOT_DIR/build/rpm-stage-$RPM_ARCH"
        rm -rf "$RPM_TOP"
        mkdir -p "$RPM_TOP"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
        cat > "$RPM_TOP/SPECS/ferrite.spec" <<EOF
Name:           ferrite
Version:        ${VERSION}
Release:        1%{?dist}
Summary:        Fast universal media & IPTV player with Rust demuxer, HDR, passthrough audio, subtitles, cast, and VA-API decode
License:        LicenseRef-MITNC-1.0
URL:            https://github.com/ngjames/ferrite
BuildArch:      ${RPM_ARCH}
AutoReqProv:    no
Requires:       gtk4, gstreamer1, gstreamer1-plugins-base, sqlite-libs, zlib, libcurl

%description
Ferrite is a clean-room universal media & IPTV player featuring SQLite FTS5 instant search,
Xtream Codes and XMLTV EPG catch-up support, H.264/HEVC/AV1 + HDR10/HDR10+/HLG/DV P5/P8
(VVC & SL-HDR/HDR Vivid opt-in via build flags), bed audio decoding + HDMI IEC 61937
bitstream passthrough, 15 subtitle formats, DLNA/AirPlay/Google Cast, Dual-Stack IPv4/IPv6
+ SOCKS5 Smart Routing, an embedded 30-tool MCP server, and GStreamer/libmpv playback.

%install
mkdir -p %{buildroot}/usr/bin
mkdir -p %{buildroot}/usr/share/applications
mkdir -p %{buildroot}/usr/share/icons/hicolor/scalable/apps
mkdir -p %{buildroot}/usr/share/icons/hicolor/256x256/apps
mkdir -p %{buildroot}/usr/share/metainfo
install -m 0755 "$OUT_DIR/ferrite" %{buildroot}/usr/bin/ferrite
install -m 0644 "$OUT_DIR/io.ngjames.ferrite.desktop" %{buildroot}/usr/share/applications/io.ngjames.ferrite.desktop
install -m 0644 "$OUT_DIR/io.ngjames.ferrite.svg" %{buildroot}/usr/share/icons/hicolor/scalable/apps/io.ngjames.ferrite.svg
install -m 0644 "$OUT_DIR/io.ngjames.ferrite.png" %{buildroot}/usr/share/icons/hicolor/256x256/apps/io.ngjames.ferrite.png
install -m 0644 "$ROOT_DIR/apps/linux/io.ngjames.ferrite.metainfo.xml" %{buildroot}/usr/share/metainfo/io.ngjames.ferrite.metainfo.xml

%files
/usr/bin/ferrite
/usr/share/applications/io.ngjames.ferrite.desktop
/usr/share/icons/hicolor/scalable/apps/io.ngjames.ferrite.svg
/usr/share/icons/hicolor/256x256/apps/io.ngjames.ferrite.png
/usr/share/metainfo/io.ngjames.ferrite.metainfo.xml
EOF
        rpmbuild --define "_topdir $RPM_TOP" -bb "$RPM_TOP/SPECS/ferrite.spec"
        find "$RPM_TOP/RPMS" -name "*.rpm" -exec cp {} "$DIST_DIR/" \;
        echo "==> Built RPM Package in $DIST_DIR/"
    fi

    # 4. Portable .AppImage (if appimagetool is installed)
    if command -v appimagetool >/dev/null 2>&1; then
        APPDIR="$ROOT_DIR/build/AppDir-$APPIMAGE_ARCH"
        rm -rf "$APPDIR"
        mkdir -p \
            "$APPDIR/usr/bin" \
            "$APPDIR/usr/share/applications" \
            "$APPDIR/usr/share/icons/hicolor/256x256/apps" \
            "$APPDIR/usr/share/metainfo"

        cp "$OUT_DIR/ferrite" "$APPDIR/usr/bin/ferrite"
        cp "$OUT_DIR/io.ngjames.ferrite.desktop" "$APPDIR/io.ngjames.ferrite.desktop"
        cp "$OUT_DIR/io.ngjames.ferrite.desktop" "$APPDIR/usr/share/applications/"
        cp "$OUT_DIR/io.ngjames.ferrite.png" "$APPDIR/io.ngjames.ferrite.png"
        cp "$OUT_DIR/io.ngjames.ferrite.png" "$APPDIR/.DirIcon"
        cp "$OUT_DIR/io.ngjames.ferrite.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/"
        cp "$ROOT_DIR/apps/linux/io.ngjames.ferrite.metainfo.xml" "$APPDIR/usr/share/metainfo/"
        cp "$ROOT_DIR/apps/linux/io.ngjames.ferrite.metainfo.xml" "$APPDIR/usr/share/metainfo/io.ngjames.ferrite.appdata.xml"

        cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
exec "$HERE/usr/bin/ferrite" "$@"
EOF
        chmod +x "$APPDIR/AppRun"

        APPIMAGE_OUT="$DIST_DIR/Ferrite-${VERSION}-linux-${APPIMAGE_ARCH}.AppImage"
        ARCH="$APPIMAGE_ARCH" APPIMAGE_EXTRACT_AND_RUN=1 appimagetool --no-appstream "$APPDIR" "$APPIMAGE_OUT"
        chmod +x "$APPIMAGE_OUT"
        echo "==> Built AppImage: $APPIMAGE_OUT"
    fi
fi
