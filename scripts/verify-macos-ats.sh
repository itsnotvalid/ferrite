#!/usr/bin/env bash
# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Live macOS CFNetwork App Transport Security (ATS) verification test.
# Proves two things directly against the live macOS URLSession / CFNetwork stack:
#   1. Negative control: an Info.plist setting BOTH NSAllowsArbitraryLoads and
#      NSAllowsLocalNetworking is REJECTED by macOS ATS with -1022
#      (NSURLErrorAppTransportSecurityRequiresSecureConnection).
#   2. Production Info.plist (apps/apple/Info.plist): remote HTTP domains,
#      remote HTTP IPv4 literals, and local HTTP servers are ALL permitted by
#      macOS CFNetwork without -1022 ATS errors.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/ferrite-ats-verify.XXXXXX")"
HTTP_PID=""
cleanup() {
    if [[ -n "$HTTP_PID" ]]; then
        kill "$HTTP_PID" >/dev/null 2>&1 || true
    fi
    rm -rf "$TMP_DIR"
}
trap cleanup EXIT

cat > "$TMP_DIR/ats_probe.swift" <<'SWIFT'
import Foundation

let args = CommandLine.arguments
guard args.count >= 2, let url = URL(string: args[1]) else {
    fputs("Usage: ATSProbe <url> [--expect-blocked | --expect-http-200]\n", stderr)
    exit(2)
}
let mode = args.count >= 3 ? args[2] : "--expect-allowed"

let cfg = URLSessionConfiguration.ephemeral
cfg.timeoutIntervalForRequest = 3
cfg.timeoutIntervalForResource = 3
cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
let session = URLSession(configuration: cfg)

final class ResultBox: @unchecked Sendable {
    var errCode: Int? = nil
    var errDomain: String? = nil
    var errDesc: String? = nil
    var statusCode: Int? = nil
}

let sem = DispatchSemaphore(value: 0)
let box = ResultBox()

session.dataTask(with: url) { _, resp, err in
    if let http = resp as? HTTPURLResponse {
        box.statusCode = http.statusCode
    }
    if let nsErr = err as NSError? {
        box.errDomain = nsErr.domain
        box.errCode = nsErr.code
        box.errDesc = nsErr.localizedDescription
    }
    sem.signal()
}.resume()

_ = sem.wait(timeout: .now() + 6)
let errDomain = box.errDomain
let errCode = box.errCode
let errDesc = box.errDesc
let statusCode = box.statusCode
let atsBlocked = (errDomain == NSURLErrorDomain && errCode == NSURLErrorAppTransportSecurityRequiresSecureConnection)

switch mode {
case "--expect-blocked":
    if !atsBlocked {
        fputs("FAIL [control]: expected ATS -1022 block for \(url), got domain=\(errDomain ?? "nil") code=\(String(describing: errCode)) http=\(String(describing: statusCode))\n", stderr)
        exit(1)
    }
    print("PASS [control]: macOS ATS blocked \(url) with -1022 as expected")
case "--expect-http-200":
    if atsBlocked || statusCode != 200 {
        fputs("FAIL [http200]: expected HTTP 200 for \(url), got http=\(String(describing: statusCode)) err=\(String(describing: errCode)) (\(errDesc ?? ""))\n", stderr)
        exit(1)
    }
    print("PASS [http200]: macOS URLSession loaded \(url) with HTTP 200")
default:
    if atsBlocked {
        fputs("FAIL [allowed]: macOS ATS rejected \(url) with -1022 (\(errDesc ?? ""))\n", stderr)
        exit(1)
    }
    print("PASS [allowed]: macOS ATS allowed \(url) (http=\(String(describing: statusCode)) err=\(String(describing: errCode)))")
}
SWIFT

echo "==> Compiling macOS CFNetwork ATS probe..."
swiftc -O "$TMP_DIR/ats_probe.swift" -o "$TMP_DIR/ATSProbe"

# 1. Negative Control: broken Info.plist with BOTH NSAllowsArbitraryLoads and NSAllowsLocalNetworking
BROKEN_APP="$TMP_DIR/BrokenATS.app"
mkdir -p "$BROKEN_APP/Contents/MacOS"
cp "$TMP_DIR/ATSProbe" "$BROKEN_APP/Contents/MacOS/ATSProbe"
cat > "$BROKEN_APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>ATSProbe</string>
    <key>CFBundleIdentifier</key>
    <string>io.ngjames.ferrite.ats-control</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSAppTransportSecurity</key>
    <dict>
        <key>NSAllowsArbitraryLoads</key>
        <true/>
        <key>NSAllowsLocalNetworking</key>
        <true/>
    </dict>
</dict>
</plist>
PLIST
codesign --force --sign - "$BROKEN_APP" >/dev/null 2>&1 || true

echo "==> Verifying negative control (NSAllowsLocalNetworking cancels NSAllowsArbitraryLoads)..."
"$BROKEN_APP/Contents/MacOS/ATSProbe" "http://ats-probe.invalid/live.m3u8" --expect-blocked

# 2. Production Info.plist bundle test
PROD_APP="$TMP_DIR/FerriteATS.app"
mkdir -p "$PROD_APP/Contents/MacOS"
cp "$TMP_DIR/ATSProbe" "$PROD_APP/Contents/MacOS/ATSProbe"
cp "$ROOT_DIR/apps/apple/Info.plist" "$PROD_APP/Contents/Info.plist"
plutil -replace CFBundleExecutable -string ATSProbe "$PROD_APP/Contents/Info.plist"
plutil -lint "$PROD_APP/Contents/Info.plist"
codesign --force --sign - "$PROD_APP" >/dev/null 2>&1 || true

echo "==> Verifying production apps/apple/Info.plist permits remote HTTP domains & IPv4 literals..."
"$PROD_APP/Contents/MacOS/ATSProbe" "http://ats-probe.invalid/live.m3u8" --expect-allowed
"$PROD_APP/Contents/MacOS/ATSProbe" "http://198.51.100.1:8080/live.m3u8" --expect-allowed

# 3. Live local HTTP playlist fetch returning HTTP 200 OK
PORT_FILE="$TMP_DIR/port.txt"
python3 - "$PORT_FILE" <<'PY' &
import http.server, socketserver, sys
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = b"#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.0,\nseg0.ts\n"
        self.send_response(200)
        self.send_header("Content-Type", "application/vnd.apple.mpegurl")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, fmt, *args):
        pass
httpd = socketserver.TCPServer(("127.0.0.1", 0), Handler)
with open(sys.argv[1], "w") as f:
    f.write(str(httpd.server_address[1]))
httpd.handle_request()
PY
HTTP_PID=$!

for _ in $(seq 1 50); do
    [[ -s "$PORT_FILE" ]] && break
    sleep 0.05
done
HTTP_PORT="$(cat "$PORT_FILE")"
"$PROD_APP/Contents/MacOS/ATSProbe" "http://127.0.0.1:${HTTP_PORT}/live.m3u8" --expect-http-200

echo "==> All macOS CFNetwork ATS verifications passed!"
