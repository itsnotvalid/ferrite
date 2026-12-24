package io.ngjames.ferrite

import io.ngjames.ferrite.player.PlaybackStats
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.Inet6Address
import java.net.InetAddress

class SecurityAuditTests {
    @Test
    fun lanDropEscapesHtmlSpecialCharacters() {
        val escaped = LanDropServer.escapeHtml("<script>alert(\"x\")</script> & 'ok'")
        assertEquals("&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &amp; &#39;ok&#39;", escaped)
    }

    @Test
    fun lanDropConstantTimeEqualsHandlesMatchAndMismatch() {
        assertTrue(LanDropServer.constantTimeEquals("abc123", "abc123"))
        assertFalse(LanDropServer.constantTimeEquals("abc123", "abc124"))
        assertFalse(LanDropServer.constantTimeEquals("abc123", "abc12"))
        assertFalse(LanDropServer.constantTimeEquals("", "a"))
    }

    @Test
    fun lanDropUrlValidatorBlocksLoopbackMetadataAndNonHttpSchemes() {
        assertTrue(LanDropServer.isSafeRemoteHttpUrl("https://iptv.example.com/list.m3u8"))
        assertTrue(LanDropServer.isSafeRemoteHttpUrl("http://cdn.example.org/epg.xml"))
        assertFalse(LanDropServer.isSafeRemoteHttpUrl("http://127.0.0.1:9876/mcp"))
        assertFalse(LanDropServer.isSafeRemoteHttpUrl("http://localhost:8765/"))
        assertFalse(LanDropServer.isSafeRemoteHttpUrl("http://169.254.169.254/latest/meta-data/"))
        assertFalse(LanDropServer.isSafeRemoteHttpUrl("file:///etc/passwd"))
        assertFalse(LanDropServer.isSafeRemoteHttpUrl("javascript:alert(1)"))
    }

    @Test
    fun classifyStreamProtocolRecognizesM3u8TsAndUdp() {
        assertEquals("m3u8", CatalogRepository.classifyStreamProtocol("https://cdn.example.com/live/index.m3u8?token=xyz"))
        assertEquals("m3u8", CatalogRepository.classifyStreamProtocol("https://cdn.example.com/playlist.m3u"))
        assertEquals("ts", CatalogRepository.classifyStreamProtocol("http://iptv.example.com/live/101.ts"))
        assertEquals("udp", CatalogRepository.classifyStreamProtocol("udp://@239.255.0.1:5000"))
        assertEquals("udp", CatalogRepository.classifyStreamProtocol("rtp://@239.255.0.2:5004"))
    }

    @Test
    fun playbackStatisticsDefaultsToAutoResolutionAndIncludesCodecFormatFields() {
        val stats = PlaybackStats(
            incomingVideoCodec = "H.265 (HEVC)",
            incomingAudioCodec = "E-AC-3",
            incomingCodec = "H.265 (HEVC) + E-AC-3",
            playbackFormat = "Hardware Surface 10-bit HDR10 (PQ) · AudioTrack PCM 48.0 kHz 5.1"
        )
        assertEquals(0, stats.activeHlsMaxHeight)
        assertTrue(stats.incomingCodec.contains("H.265"))
        assertTrue(stats.playbackFormat.contains("HDR10"))
    }

    @Test
    fun formatIpHostLiteralHandlesIpv4Ipv6ZoneIdsAndNull() {
        assertNull(CatalogRepository.formatIpHostLiteral(null))
        assertEquals("203.0.113.10", CatalogRepository.formatIpHostLiteral(InetAddress.getByName("203.0.113.10")))
        assertEquals("[2001:db8:0:0:0:0:0:1]", CatalogRepository.formatIpHostLiteral(InetAddress.getByName("2001:db8::1")))
        val scopedIpv6 = Inet6Address.getByAddress(
            null,
            byteArrayOf(
                0xfe.toByte(), 0x80.toByte(), 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 1
            ),
            7
        )
        assertEquals("[fe80:0:0:0:0:0:0:1]", CatalogRepository.formatIpHostLiteral(scopedIpv6))
    }
}
