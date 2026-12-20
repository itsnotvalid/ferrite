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
    private var serverSocket: ServerSocket? = null
    private var acceptThread: Thread? = null

    val listeningUrl: String
        get() = "http://${resolveLanIpv4() ?: "android-tv.local"}:$port"

    fun start() {
        if (!active.compareAndSet(false, true)) return
        acceptThread = Thread({
            try {
                val srv = ServerSocket(port)
                serverSocket = srv
                while (active.get()) {
                    val sock = srv.accept()
                    sock.soTimeout = 5_000
                    sock.use { client ->
                        val rawBytes = ByteArray(262_144)
                        val n = client.getInputStream().read(rawBytes)
                        if (n > 0) {
                            val req = String(rawBytes, 0, n, Charsets.UTF_8)
                            var banner: String? = null
                            if (req.startsWith("POST ")) {
                                val splitIdx = req.indexOf("\r\n\r\n")
                                if (splitIdx >= 0) {
                                    val form = parseForm(req.substring(splitIdx + 4))
                                    onSubmission(form)
                                    banner = "Sent to Ferrite TV!"
                                }
                            }
                            val html = buildPortalHtml(banner).toByteArray(Charsets.UTF_8)
                            val hdr = (
                                "HTTP/1.1 200 OK\r\n" +
                                    "Content-Type: text/html; charset=utf-8\r\n" +
                                    "Content-Length: ${html.size}\r\n" +
                                    "Connection: close\r\n\r\n"
                                ).toByteArray(Charsets.UTF_8)
                            val out = client.getOutputStream()
                            out.write(hdr)
                            out.write(html)
                            out.flush()
                        }
                    }
                }
            } catch (_: Throwable) {
                active.set(false)
            }
        }, "ferrite-lan-drop").also { it.start() }
    }

    fun stop() {
        active.set(false)
        try { serverSocket?.close() } catch (_: Throwable) {}
        serverSocket = null
    }

    private fun parseForm(body: String): Map<String, String> {
        val map = HashMap<String, String>()
        for (pair in body.split('&')) {
            val eq = pair.indexOf('=')
            if (eq <= 0) continue
            val k = URLDecoder.decode(pair.substring(0, eq), "UTF-8")
            val v = URLDecoder.decode(pair.substring(eq + 1), "UTF-8")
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
            "<div style='padding:12px;background:#14532d;border-radius:8px;margin-bottom:16px;'>$banner</div>"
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
              <input type="hidden" name="mode" value="url">
              <input name="name" placeholder="Source Name">
              <input name="url" placeholder="https://example.com/playlist.m3u8" required>
              <input name="epg" placeholder="Optional https://example.com/epg.xml.gz">
              <button type="submit">Send M3U to Android TV</button>
            </form>
            <form class="card" method="POST" action="/">
              <h3>Xtream Codes Account</h3>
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
}
