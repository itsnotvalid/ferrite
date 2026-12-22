package io.ngjames.ferrite

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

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
}
