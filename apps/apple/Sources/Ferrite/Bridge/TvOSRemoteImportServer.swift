// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import Foundation
import Network
import Observation

/// Embedded LAN HTTP web portal (`http://<device-ip>:8765`) built on Apple's `Network.framework`.
/// Designed primarily for Apple TV (`tvOS`) so users can push M3U URLs, raw M3U playlists, or
/// Xtream Codes credentials from a phone or laptop browser without typing long URLs via Siri Remote.
@Observable
@MainActor
public final class LanRemoteImportServer {
    public private(set) var isRunning: Bool = false
    public private(set) var listeningURL: String?
    public private(set) var lastSubmissionStatus: String?

    private var listener: NWListener?
    private weak var viewModel: AppViewModel?
    private let csrfToken: String = UUID().uuidString.replacingOccurrences(of: "-", with: "")

    public init(viewModel: AppViewModel? = nil) {
        self.viewModel = viewModel
    }

    public func attach(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public func start(port: UInt16 = 8765) {
        guard !isRunning else { return }
        guard let nwPort = NWEndpoint.Port(rawValue: port),
              let listener = try? NWListener(using: .tcp, on: nwPort)
        else {
            lastSubmissionStatus = "Unable to bind LAN port \(port)"
            return
        }

        self.listener = listener
        let hostIP = Self.primaryLANIPv4Address() ?? "apple-tv.local"
        self.listeningURL = "http://\(hostIP):\(port)"
        self.isRunning = true
        let token = self.csrfToken

        listener.newConnectionHandler = { [weak self] conn in
            conn.start(queue: .global(qos: .userInitiated))
            Self.handleHTTPConnection(conn, csrfToken: token) { [weak self] payload in
                Task { @MainActor [weak self] in
                    await self?.processSubmittedForm(payload)
                }
            }
        }
        listener.start(queue: .global(qos: .userInitiated))
    }

    public func stop() {
        listener?.cancel()
        listener = nil
        isRunning = false
        listeningURL = nil
    }

    private func processSubmittedForm(_ form: [String: String]) async {
        guard let vm = viewModel else { return }
        let mode = form["mode"] ?? "url"
        let name = (form["name"] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)

        switch mode {
        case "xtream":
            let srv = (form["server"] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let usr = (form["username"] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let pwd = form["password"] ?? ""
            guard !srv.isEmpty, !usr.isEmpty else { return }
            lastSubmissionStatus = "Importing Xtream source…"
            await vm.importFromXtream(
                name: name.isEmpty ? "Xtream TV" : name,
                serverURL: srv,
                username: usr,
                password: pwd
            )
            lastSubmissionStatus = "Imported Xtream source!"
        case "paste":
            let raw = form["raw"] ?? ""
            guard !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
            vm.importFromText(name: name.isEmpty ? "LAN Playlist" : name, rawText: raw)
            lastSubmissionStatus = "Imported pasted playlist!"
        default:
            let url = (form["url"] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let epg = (form["epg"] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard !url.isEmpty else { return }
            lastSubmissionStatus = "Downloading M3U playlist…"
            await vm.importFromURL(name: name.isEmpty ? "LAN M3U" : name, urlString: url)
            if !epg.isEmpty {
                await vm.syncEPGURLs([epg])
            }
            lastSubmissionStatus = "Imported M3U playlist!"
        }
    }

    nonisolated private static func handleHTTPConnection(
        _ conn: NWConnection,
        csrfToken: String,
        onForm: @escaping @Sendable ([String: String]) -> Void
    ) {
        Self.receiveHTTPRequest(conn, buffer: Data(), csrfToken: csrfToken, onForm: onForm)
    }

    nonisolated private static func receiveHTTPRequest(
        _ conn: NWConnection,
        buffer: Data,
        csrfToken: String,
        onForm: @escaping @Sendable ([String: String]) -> Void
    ) {
        let maxBytes = 524_288
        conn.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { data, _, isComplete, error in
            if error != nil {
                conn.cancel()
                return
            }
            var acc = buffer
            if let data {
                acc.append(data)
            }
            if acc.count > maxBytes {
                Self.sendHTTPResponse(conn, status: "413 Payload Too Large", body: "Request too large")
                return
            }

            let sep = Data("\r\n\r\n".utf8)
            if let headerEndRange = acc.range(of: sep) {
                let headerData = acc[..<headerEndRange.lowerBound]
                let headerText = String(data: headerData, encoding: .utf8) ?? ""
                let contentLength = Self.parseContentLength(headerText)
                if contentLength < 0 || contentLength > maxBytes {
                    Self.sendHTTPResponse(conn, status: "413 Payload Too Large", body: "Payload too large")
                    return
                }
                let bodyStart = headerEndRange.upperBound
                let receivedBody = acc.count - bodyStart
                if receivedBody < contentLength && !isComplete {
                    Self.receiveHTTPRequest(conn, buffer: acc, csrfToken: csrfToken, onForm: onForm)
                    return
                }

                let isPost = headerText.hasPrefix("POST ")
                if isPost {
                    let bodySlice = acc[bodyStart..<min(acc.count, bodyStart + contentLength)]
                    let bodyStr = String(data: bodySlice, encoding: .utf8) ?? ""
                    let parsed = Self.parseURLEncodedForm(bodyStr)
                    guard parsed["csrf"] == csrfToken else {
                        Self.sendHTTPResponse(
                            conn,
                            status: "403 Forbidden",
                            body: Self.portalHTML(csrfToken: csrfToken, banner: "Session token expired — reload page and retry.")
                        )
                        return
                    }
                    onForm(parsed)
                    Self.sendHTTPResponse(
                        conn,
                        status: "200 OK",
                        body: Self.portalHTML(csrfToken: csrfToken, banner: "Sent to Ferrite! Check your TV screen.")
                    )
                } else {
                    Self.sendHTTPResponse(
                        conn,
                        status: "200 OK",
                        body: Self.portalHTML(csrfToken: csrfToken, banner: nil)
                    )
                }
                return
            }

            if isComplete || acc.isEmpty {
                conn.cancel()
            } else {
                Self.receiveHTTPRequest(conn, buffer: acc, csrfToken: csrfToken, onForm: onForm)
            }
        }
    }

    nonisolated internal static func parseContentLength(_ headerText: String) -> Int {
        var found: Int? = nil
        for line in headerText.split(separator: "\r\n") {
            if let colon = line.firstIndex(of: ":") {
                let key = line[..<colon].trimmingCharacters(in: .whitespaces).lowercased()
                if key == "transfer-encoding" {
                    return -1
                }
                if key == "content-length" {
                    let val = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
                    guard let parsed = Int(val), parsed >= 0 else { return -1 }
                    if let prev = found, prev != parsed {
                        return -1
                    }
                    found = parsed
                }
            }
        }
        return found ?? 0
    }

    nonisolated internal static func escapeHTML(_ raw: String) -> String {
        var out = ""
        out.reserveCapacity(raw.count + 16)
        for ch in raw {
            switch ch {
            case "&": out.append("&amp;")
            case "<": out.append("&lt;")
            case ">": out.append("&gt;")
            case "\"": out.append("&quot;")
            case "'": out.append("&#39;")
            default: out.append(ch)
            }
        }
        return out
    }

    nonisolated private static func sendHTTPResponse(_ conn: NWConnection, status: String, body: String) {
        let bodyBytes = Data(body.utf8)
        let header = """
        HTTP/1.1 \(status)\r
        Content-Type: text/html; charset=utf-8\r
        X-Content-Type-Options: nosniff\r
        Referrer-Policy: no-referrer\r
        Content-Length: \(bodyBytes.count)\r
        Connection: close\r
        \r

        """
        var packet = Data(header.utf8)
        packet.append(bodyBytes)
        conn.send(content: packet, completion: .contentProcessed { _ in conn.cancel() })
    }

    nonisolated private static func parseURLEncodedForm(_ raw: String) -> [String: String] {
        var out: [String: String] = [:]
        for pair in raw.split(separator: "&") {
            let kv = pair.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
            guard kv.count == 2 else { continue }
            let k = String(kv[0]).replacingOccurrences(of: "+", with: " ").removingPercentEncoding ?? String(kv[0])
            let v = String(kv[1]).replacingOccurrences(of: "+", with: " ").removingPercentEncoding ?? String(kv[1])
            out[k] = v
        }
        return out
    }

    nonisolated private static func portalHTML(csrfToken: String, banner: String?) -> String {
        let bannerHTML = banner.map {
            "<div style='padding:12px;background:#14532d;border-radius:8px;margin-bottom:16px;'>\(escapeHTML($0))</div>"
        } ?? ""
        return """
        <!doctype html><html><head><meta charset="utf-8">
        <meta name="viewport" content="width=device-width,initial-scale=1">
        <title>Ferrite LAN Importer</title>
        <style>
        body{font-family:-apple-system,system-ui,sans-serif;background:#090a0f;color:#f3f4f6;max-width:540px;margin:24px auto;padding:0 16px;}
        .card{background:#141722;border:1px solid #262b3d;border-radius:12px;padding:16px;margin-bottom:16px;}
        input,textarea,button{width:100%;box-sizing:border-box;margin-top:8px;padding:10px;border-radius:8px;border:1px solid #32394f;background:#0d0f17;color:#fff;}
        button{background:#2563eb;border:none;font-weight:600;cursor:pointer;margin-top:12px;}
        h2{margin:0 0 8px 0;font-size:17px;}
        </style></head><body>
        <h1>Ferrite · LAN Playlist Drop</h1>
        \(bannerHTML)
        <form class="card" method="POST" action="/">
          <h2>1. M3U / M3U8 URL + XMLTV EPG</h2>
          <input type="hidden" name="csrf" value="\(csrfToken)">
          <input type="hidden" name="mode" value="url">
          <input name="name" placeholder="Source Name (e.g. Living Room)">
          <input name="url" placeholder="https://example.com/playlist.m3u8" required>
          <input name="epg" placeholder="Optional https://example.com/epg.xml.gz">
          <button type="submit">Send M3U URL to TV</button>
        </form>
        <form class="card" method="POST" action="/">
          <h2>2. Xtream Codes Account</h2>
          <input type="hidden" name="csrf" value="\(csrfToken)">
          <input type="hidden" name="mode" value="xtream">
          <input name="name" placeholder="Source Name (e.g. Sports)">
          <input name="server" placeholder="http://panel.example.com:8080" required>
          <input name="username" placeholder="Username" required>
          <input name="password" type="password" placeholder="Password" required>
          <button type="submit">Send Xtream Account to TV</button>
        </form>
        <form class="card" method="POST" action="/">
          <h2>3. Paste Raw M3U / #genre# TXT</h2>
          <input type="hidden" name="csrf" value="\(csrfToken)">
          <input type="hidden" name="mode" value="paste">
          <input name="name" placeholder="Custom Playlist">
          <textarea name="raw" rows="5" placeholder="#EXTM3U..." required></textarea>
          <button type="submit">Send Raw Playlist to TV</button>
        </form>
        </body></html>
        """
    }

    nonisolated private static func primaryLANIPv4Address() -> String? {
        var ifaddr: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddr) == 0, let first = ifaddr else { return nil }
        defer { freeifaddrs(ifaddr) }

        var ptr: UnsafeMutablePointer<ifaddrs>? = first
        while let cur = ptr {
            let flags = Int32(cur.pointee.ifa_flags)
            if (flags & (IFF_UP | IFF_RUNNING)) == (IFF_UP | IFF_RUNNING),
               (flags & IFF_LOOPBACK) == 0,
               let addr = cur.pointee.ifa_addr,
               addr.pointee.sa_family == UInt8(AF_INET)
            {
                let name = String(cString: cur.pointee.ifa_name)
                if name.hasPrefix("en") || name.hasPrefix("eth") || name.hasPrefix("wlan") {
                    var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                    if getnameinfo(
                        addr,
                        socklen_t(addr.pointee.sa_len),
                        &host,
                        socklen_t(host.count),
                        nil,
                        0,
                        NI_NUMERICHOST
                    ) == 0 {
                        return String(cString: host)
                    }
                }
            }
            ptr = cur.pointee.ifa_next
        }
        return nil
    }
}
