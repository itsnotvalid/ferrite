// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite

import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.URLDecoder
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Zero-dependency embedded LAN HTTP portal (`http://<tv-ip>:8765`) for Android TV / Google TV,
 * allowing users to push M3U URLs, raw M3U playlists, or Xtream Codes credentials from a phone
 * or laptop browser on the same Wi-Fi without typing URLs via a TV D-pad remote.
 */
class LanDropServer(
    private val port: Int = 8765,
    private val onSubmission: (Map<String, String>) -> Unit
) {
    private val active = AtomicBoolean(false)
    @Volatile
    private var serverSocket: ServerSocket? = null
    @Volatile
    private var acceptThread: Thread? = null
    private val clientPool = java.util.concurrent.Executors.newFixedThreadPool(4)
    private val csrfToken: String = java.util.UUID.randomUUID().toString().replace("-", "")

    val listeningUrl: String
        get() = "http://${resolveLanIpv4() ?: "android-tv.local"}:$port"

    fun start() {
        if (!active.compareAndSet(false, true)) return
        acceptThread = Thread({
            try {
                val srv = ServerSocket(port)
                serverSocket = srv
                while (active.get()) {
                    val sock = try {
                        srv.accept()
                    } catch (_: Throwable) {
                        if (!active.get()) break
                        continue
                    }
                    clientPool.execute {
                        try {
                            sock.soTimeout = 5_000
                            sock.use { client ->
                                handleClient(client)
                            }
                        } catch (_: Throwable) {
                            // Isolate per-client errors so a single malformed request cannot kill the server
                        }
                    }
                }
            } catch (_: Throwable) {
                active.set(false)
            }
        }, "ferrite-lan-drop").also { it.start() }
    }

    private fun handleClient(client: java.net.Socket) {
        val inp = client.getInputStream()
        val headerBuf = java.io.ByteArrayOutputStream()
        val tmp = ByteArray(4096)
        var headerEnd = -1
        var state = 0
        var scanned = 0
        while (headerBuf.size() < 32_768) {
            val n = inp.read(tmp)
            if (n <= 0) break
            headerBuf.write(tmp, 0, n)
            for (i in 0 until n) {
                val b = tmp[i]
                state = when {
                    state == 0 && b == 13.toByte() -> 1
                    state == 1 && b == 10.toByte() -> 2
                    state == 2 && b == 13.toByte() -> 3
                    state == 3 && b == 10.toByte() -> {
                        headerEnd = scanned + i - 3
                        4
                    }
                    b == 13.toByte() -> 1
                    else -> 0
                }
                if (headerEnd >= 0) break
            }
            scanned += n
            if (headerEnd >= 0) break
        }
        if (headerEnd < 0) return

        val allInitial = headerBuf.toByteArray()
        val hdrText = String(allInitial, 0, headerEnd, Charsets.UTF_8)
        val lines = hdrText.split("\r\n")
        val firstLine = lines.firstOrNull() ?: return
        val method = firstLine.substringBefore(' ').uppercase()

        var contentLength = 0
        var hasContentLength = false
        var hostHdr: String? = null
        var originHdr: String? = null
        for (line in lines.drop(1)) {
            val idx = line.indexOf(':')
            if (idx <= 0) continue
            val k = line.substring(0, idx).trim().lowercase()
            val v = line.substring(idx + 1).trim()
            when (k) {
                "content-length" -> {
                    hasContentLength = true
                    contentLength = v.toIntOrNull() ?: -1
                }
                "host" -> hostHdr = v
                "origin" -> originHdr = v
            }
        }

        val maxBodyBytes = 512 * 1024
        if (hasContentLength && contentLength < 0) {
            writeHttp(client, 400, "Bad Request", "text/plain; charset=utf-8", "Invalid Content-Length")
            return
        }
        if (contentLength > maxBodyBytes) {
            writeHttp(client, 413, "Payload Too Large", "text/plain; charset=utf-8", "Payload too large")
            return
        }

        if (method == "POST") {
            if (originHdr != null && !isSameOrigin(originHdr, hostHdr)) {
                writeHttp(client, 403, "Forbidden", "text/plain; charset=utf-8", "Cross-origin POST rejected")
                return
            }
        }

        val bodyOut = java.io.ByteArrayOutputStream()
        val bodyStart = headerEnd + 4
        if (bodyStart < allInitial.size && contentLength > 0) {
            bodyOut.write(allInitial, bodyStart, (allInitial.size - bodyStart).coerceAtMost(contentLength))
        }
        while (bodyOut.size() < contentLength) {
            val rem = contentLength - bodyOut.size()
            val n = inp.read(tmp, 0, rem.coerceAtMost(tmp.size))
            if (n <= 0) break
            bodyOut.write(tmp, 0, n)
        }

        var banner: String? = null
        if (method == "POST") {
            val reqPath = firstLine.split(' ').getOrNull(1)?.substringBefore('?') ?: ""
            if (reqPath != "/" && reqPath != "/import") {
                writeHttp(client, 404, "Not Found", "text/plain; charset=utf-8", "Not found")
                return
            }
            val bodyStr = String(bodyOut.toByteArray(), Charsets.UTF_8)
            val form = parseForm(bodyStr)
            val providedCsrf = form["csrf"] ?: ""
            if (!constantTimeEquals(providedCsrf, csrfToken)) {
                writeHttp(client, 403, "Forbidden", "text/html; charset=utf-8", buildPortalHtml("Session expired — reload page and retry."))
                return
            }
            val candidateUrls = listOfNotNull(form["url"], form["epg"], form["server"]).filter { it.isNotBlank() }
            if (candidateUrls.any { !isSafeRemoteHttpUrl(it) }) {
                writeHttp(client, 400, "Bad Request", "text/html; charset=utf-8", buildPortalHtml("Blocked unsupported or local/loopback URL."))
                return
            }
            onSubmission(form)
            banner = "Sent to Ferrite TV!"
        }
        writeHttp(client, 200, "OK", "text/html; charset=utf-8", buildPortalHtml(banner))
    }

    private fun findHeaderEnd(buf: ByteArray): Int {
        for (i in 0..(buf.size - 4)) {
            if (buf[i] == 13.toByte() && buf[i + 1] == 10.toByte() &&
                buf[i + 2] == 13.toByte() && buf[i + 3] == 10.toByte()
            ) {
                return i
            }
        }
        return -1
    }

    private fun isSameOrigin(origin: String, host: String?): Boolean {
        val h = host?.trim()?.takeIf { it.isNotEmpty() } ?: return false
        val stripped = origin.trim()
            .removePrefix("http://")
            .removePrefix("https://")
            .substringBefore('/')
        return stripped.isNotEmpty() && stripped.equals(h, ignoreCase = true)
    }

    private fun writeHttp(
        client: java.net.Socket,
        status: Int,
        reason: String,
        contentType: String,
        body: String
    ) {
        val bytes = body.toByteArray(Charsets.UTF_8)
        val hdr = (
            "HTTP/1.1 $status $reason\r\n" +
                "Content-Type: $contentType\r\n" +
                "Content-Length: ${bytes.size}\r\n" +
                "X-Content-Type-Options: nosniff\r\n" +
                "Referrer-Policy: no-referrer\r\n" +
                "Connection: close\r\n\r\n"
            ).toByteArray(Charsets.UTF_8)
        val out = client.getOutputStream()
        out.write(hdr)
        out.write(bytes)
        out.flush()
    }

    fun stop() {
        active.set(false)
        try { serverSocket?.close() } catch (_: Throwable) {}
        serverSocket = null
        acceptThread?.interrupt()
        acceptThread = null
        try { clientPool.shutdownNow() } catch (_: Throwable) {}
    }

    private fun parseForm(body: String): Map<String, String> {
        val map = HashMap<String, String>()
        for (pair in body.split('&')) {
            val eq = pair.indexOf('=')
            if (eq <= 0) continue
            val k = runCatching { URLDecoder.decode(pair.substring(0, eq), "UTF-8") }.getOrNull() ?: continue
            val v = runCatching { URLDecoder.decode(pair.substring(eq + 1), "UTF-8") }.getOrNull() ?: continue
            map[k] = v
        }
        return map
    }

    private fun resolveLanIpv4(): String? {
        return try {
            val ifaces = NetworkInterface.getNetworkInterfaces() ?: return null
            for (nif in ifaces) {
                if (!nif.isUp || nif.isLoopback) continue
                for (addr in nif.inetAddresses) {
                    if (addr is Inet4Address && !addr.isLoopbackAddress) {
                        return addr.hostAddress
                    }
                }
            }
            null
        } catch (_: Throwable) {
            null
        }
    }

    private fun buildPortalHtml(banner: String?): String {
        val b = if (banner != null) {
            "<div style='padding:12px;background:#14532d;border-radius:8px;margin-bottom:16px;'>${escapeHtml(banner)}</div>"
        } else ""
        return """
            <!doctype html><html><head><meta charset="utf-8">
            <meta name="viewport" content="width=device-width,initial-scale=1">
            <title>Ferrite Android TV Importer</title>
            <style>
            body{font-family:system-ui,sans-serif;background:#090a0f;color:#f3f4f6;max-width:520px;margin:24px auto;padding:0 16px;}
            .card{background:#141722;border:1px solid #262b3d;border-radius:12px;padding:16px;margin-bottom:16px;}
            input,textarea,button{width:100%;box-sizing:border-box;margin-top:8px;padding:10px;border-radius:8px;border:1px solid #32394f;background:#0d0f17;color:#fff;}
            button{background:#2563eb;border:none;font-weight:600;cursor:pointer;margin-top:12px;}
            </style></head><body>
            <h1>Ferrite · Android TV LAN Drop</h1>$b
            <form class="card" method="POST" action="/">
              <h3>M3U / M3U8 URL + Optional XMLTV EPG</h3>
              <input type="hidden" name="csrf" value="$csrfToken">
              <input type="hidden" name="mode" value="url">
              <input name="name" placeholder="Source Name">
              <input name="url" placeholder="https://example.com/playlist.m3u8" required>
              <input name="epg" placeholder="Optional https://example.com/epg.xml.gz">
              <button type="submit">Send M3U to Android TV</button>
            </form>
            <form class="card" method="POST" action="/">
              <h3>Xtream Codes Account</h3>
              <input type="hidden" name="csrf" value="$csrfToken">
              <input type="hidden" name="mode" value="xtream">
              <input name="name" placeholder="Source Name">
              <input name="server" placeholder="http://panel.example.com:8080" required>
              <input name="username" placeholder="Username" required>
              <input name="password" type="password" placeholder="Password" required>
              <button type="submit">Send Xtream to Android TV</button>
            </form>
            </body></html>
        """.trimIndent()
    }

    companion object {
        fun escapeHtml(raw: String): String = buildString(raw.length + 16) {
            for (ch in raw) {
                when (ch) {
                    '&' -> append("&amp;")
                    '<' -> append("&lt;")
                    '>' -> append("&gt;")
                    '"' -> append("&quot;")
                    '\'' -> append("&#39;")
                    else -> append(ch)
                }
            }
        }

        fun constantTimeEquals(a: String, b: String): Boolean {
            return java.security.MessageDigest.isEqual(
                a.toByteArray(Charsets.UTF_8),
                b.toByteArray(Charsets.UTF_8)
            )
        }

        fun isSafeRemoteHttpUrl(raw: String): Boolean {
            val trimmed = raw.trim()
            if (trimmed.isEmpty() || trimmed.contains('\r') || trimmed.contains('\n')) return false
            val uri = try { java.net.URI(trimmed) } catch (_: Throwable) { return false }
            val scheme = uri.scheme?.lowercase() ?: return false
            if (scheme != "http" && scheme != "https") return false
            val host = uri.host?.lowercase()?.trim('[', ']') ?: return false
            if (host == "localhost" || host.endsWith(".localhost") || host == "127.0.0.1" || host == "::1" || host == "0.0.0.0") {
                return false
            }
            if (host.startsWith("169.254.") || host.startsWith("fe80:")) return false
            return true
        }
    }
}
