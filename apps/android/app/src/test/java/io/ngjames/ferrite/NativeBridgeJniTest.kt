// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// End-to-end Kotlin JVM JNI verification suite testing the production
// `io.ngjames.ferrite.NativeBridge` against `libferrite_ffi.so`.

package io.ngjames.ferrite

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.HttpURLConnection
import java.net.URI
import java.nio.ByteBuffer
import java.nio.ByteOrder

class NativeBridgeJniTest {
    @Test
    fun probeRoutingAndHlsVariantOptionsSubtitlesAndFmp4Init() {
        assertEquals(1, NativeBridge.nativeProbeStream("http://x.test/live.ts", null, null))
        assertEquals(2, NativeBridge.nativeProbeStream("https://x.test/index.m3u8", null, null))
        assertEquals(3, NativeBridge.nativeProbeStream("https://x.test/live.flv", null, null))
        assertEquals(4, NativeBridge.nativeProbeStream("rtp://@239.255.0.1:5000", null, null))

        val hls = NativeBridge.nativeHlsCreate(2)
        assertNotEquals(0L, hls)
        try {
            val masterHls = """
                #EXTM3U
                #EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="Traditional Chinese",LANGUAGE="zh",DEFAULT=YES,URI="zh.m3u8"
                #EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1280x720,VIDEO-RANGE=SDR,CODECS="avc1.64001f,mp4a.40.2",SUBTITLES="subs"
                720p.m3u8
                #EXT-X-STREAM-INF:BANDWIDTH=5200000,RESOLUTION=1920x1080,VIDEO-RANGE=SDR,CODECS="avc1.640028,mp4a.40.2",SUBTITLES="subs"
                1080p.m3u8
                #EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=3840x2160,VIDEO-RANGE=SDR,CODECS="hvc1.1.6.L150.B0,mp4a.40.2",SUBTITLES="subs"
                sdr.m3u8
                #EXT-X-STREAM-INF:BANDWIDTH=12000000,RESOLUTION=3840x2160,VIDEO-RANGE=PQ,CODECS="hvc1.2.4.L153.B0,ec-3",SUBTITLES="subs"
                hdr10.m3u8
            """.trimIndent() + "\n"

            val variants = NativeBridge.nativeHlsParseVariantsJson("https://x.test/master.m3u8", masterHls)
            assertTrue(
                "Unexpected HLS variants: $variants",
                variants.contains("\"height\":2160") &&
                    variants.contains("\"height\":1080") &&
                    variants.contains("\"height\":720")
            )

            val autoHdr = NativeBridge.nativeHlsIngestWithOptionsJson(
                hls, "https://x.test/master.m3u8", masterHls, 0L, 0, "hdr10"
            )
            assertTrue(
                "Unexpected Auto HLS variant: $autoHdr",
                autoHdr.contains("hdr10.m3u8") && autoHdr.contains("\"videoRange\":\"PQ\"")
            )

            val cap1080 = NativeBridge.nativeHlsIngestWithOptionsJson(
                hls, "https://x.test/master.m3u8", masterHls, 0L, 1080, "auto"
            )
            assertTrue(
                "Unexpected 1080p capped variant: $cap1080",
                cap1080.contains("1080p.m3u8") && cap1080.contains("\"height\":1080")
            )

            val cap720 = NativeBridge.nativeHlsIngestWithOptionsJson(
                hls, "https://x.test/master.m3u8", masterHls, 0L, 720, "auto"
            )
            assertTrue(
                "Unexpected 720p capped variant: $cap720",
                cap720.contains("720p.m3u8") && cap720.contains("\"height\":720")
            )

            val sdrVar = NativeBridge.nativeHlsIngestWithHdrJson(
                hls, "https://x.test/master.m3u8", masterHls, 0L, "sdr"
            )
            assertTrue("Unexpected HLS SDR variant: $sdrVar", sdrVar.contains("sdr.m3u8"))

            val subRends = NativeBridge.nativeHlsParseSubtitlesJson("https://x.test/master.m3u8", masterHls)
            assertTrue("Unexpected HLS subtitle renditions: $subRends", subRends.contains("https://x.test/zh.m3u8"))

            val mediaUrl = "https://x.test/live/index.m3u8"
            val splitAudio = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900000,AUDIO=\"a\"\nvideo.m3u8\n" +
                "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"English\",URI=\"audio.m3u8\"\n"
            val split = NativeBridge.nativeHlsIngestWithOptionsJson(hls, mediaUrl, splitAudio, 0L, 0, "auto")
            assertTrue(
                split,
                split.contains("\"kind\":\"variant\"") &&
                    split.contains("\"uri\":\"https://x.test/live/video.m3u8\"") &&
                    split.contains("\"audioUri\":\"https://x.test/live/audio.m3u8\"") &&
                    split.contains("\"hasExternalAudio\":true") &&
                    !split.contains("hls_external_audio")
            )

            val mixed = splitAudio + "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"French\",DEFAULT=YES\n"
            val embedded = NativeBridge.nativeHlsIngestJson(hls, mediaUrl, mixed, 0L)
            assertTrue(embedded, embedded.contains("\"audioUri\":null") && embedded.contains("\"hasExternalAudio\":false"))
            val alternate = NativeBridge.nativeHlsIngestJson(hls, mediaUrl, mixed.replace(",DEFAULT=YES", ""), 0L)
            assertTrue(alternate, alternate.contains("\"reason\":\"hls_external_audio\"") && !alternate.contains("video.m3u8"))

            val empty = NativeBridge.nativeHlsIngestWithOptionsJson(
                hls, mediaUrl, "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n", 0L, 0, "auto"
            )
            assertTrue(empty, empty.contains("\"initMapUri\":null") && empty.contains("\"segments\":[]"))

            val media = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2,\npart.m4s\n"
            val ranged = media.replace("part.m4s", "#EXT-X-BYTERANGE:500@800\npart.m4s")
            val fallback = NativeBridge.nativeHlsIngestWithOptionsJson(hls, mediaUrl, ranged, 0L, 0, "auto")
            assertTrue(fallback, fallback.contains("\"reason\":\"hls_byte_range\"") && !fallback.contains("segments"))

            val segments = NativeBridge.nativeHlsIngestWithOptionsJson(hls, mediaUrl, media, 0L, 0, "auto")
            assertTrue(
                segments,
                segments.contains("\"initMapUri\":\"https://x.test/live/init.mp4\"") &&
                    segments.contains("https://x.test/live/part.m4s")
            )
        } finally {
            NativeBridge.nativeHlsDestroy(hls)
        }
    }

    @Test
    fun storeCatalogXtreamEpgCatchupSettingsSmartRouteCastMcpAndLibrary() {
        val store = NativeBridge.nativeStoreOpenInMemory()
        assertNotEquals(0L, store)
        try {
            val defSt = NativeBridge.nativeStoreGetSettingsJson(store)
            assertTrue(
                "Unexpected defaults: $defSt",
                defSt.contains("\"hlsMaxHeight\":0") && defSt.contains("\"sidebarWidth\":240")
            )

            val xtUrls = NativeBridge.nativeXtreamApiUrlsJson("panel.hk:8080", "alice", "pw123")
            assertTrue(xtUrls.contains("player_api.php"))

            val auth = """{"user_info":{"auth":1,"status":"Active","max_connections":"3"}}"""
            val cats = """[{"category_id":"10","category_name":"HK News"}]"""
            val streams = """[{"stream_id":77,"name":"TVB News HD","category_id":"10","epg_channel_id":"tvb.news","tv_archive":1,"tv_archive_duration":7}]"""

            val imp = NativeBridge.nativeStoreImportXtreamJson(
                store, 0L, "HK Panel", "http://panel.hk:8080", "alice", "pw123", auth, cats, streams
            )
            assertTrue("Unexpected import JSON: $imp", imp.contains("\"maxConnections\":3"))

            val m3u8Playlist = "#EXTM3U\n" +
                "#EXTINF:-1 group-title=\"HK Free\",RTHK 32 HLS\n" +
                "https://rthk.example.hk/live/32.m3u8\n"
            NativeBridge.nativeStoreImportPlaylistJson(store, 0L, "HK Free HLS", null, m3u8Playlist)

            val filteredM3u8 = NativeBridge.nativeStoreListChannelsFilteredJson(
                store, 0L, null, false, "m3u8", "RTHK"
            )
            assertTrue(
                "Unexpected filtered M3U8 channels: $filteredM3u8",
                filteredM3u8.contains("RTHK 32 HLS") && !filteredM3u8.contains("TVB News HD")
            )

            val ftsHits = NativeBridge.nativeStoreSearchChannelsJson(store, "TVB", 20)
            assertTrue("Unexpected FTS5 hits: $ftsHits", ftsHits.contains("TVB News HD"))

            val xmltv = """<?xml version="1.0" encoding="UTF-8"?>""" +
                """<tv><channel id="tvb.news"><display-name>TVB News</display-name></channel>""" +
                """<programme start="20261220160000 +0800" stop="20261220170000 +0800" channel="tvb.news">""" +
                """<title>Evening News @ 4</title></programme></tv>"""
            val nowTs = 1797755400L // 2026-12-20 16:30:00 +0800
            val epgSum = NativeBridge.nativeStoreImportEpgBytesJson(store, xmltv.toByteArray(Charsets.UTF_8), 0L)
            assertTrue("Unexpected EPG summary: $epgSum", epgSum.contains("\"matchedChannels\":1"))

            val nowPlaying = NativeBridge.nativeStoreListNowPlayingJson(store, 0L, nowTs)
            assertTrue(nowPlaying.contains("Evening News @ 4"))

            val cu = NativeBridge.nativeStoreResolveCatchupUrl(store, 1L, nowTs - 7200, nowTs - 3600, nowTs)
            assertNotNull("Expected catchup URL", cu)
            assertTrue("Unexpected catchup: $cu", cu!!.contains("/timeshift/alice/pw123/60/"))

            val settings = NativeBridge.nativeStoreUpdateSettingsJson(
                store,
                """{"mcpEnabled":true,"defaultVolume":0.65,"hdrPreference":"hdr10","decodeMode":"software","hlsMaxHeight":720,"sidebarWidth":280,"backgroundPlayOffscreen":true,"subtitlesEnabled":true,"ipStackMode":"auto","proxyMode":"smart","proxyUrl":"http://127.0.0.1:8888"}"""
            )
            assertTrue(
                "Bad settings: $settings",
                settings.contains("\"mcpEnabled\":true") &&
                    settings.contains("\"decodeMode\":\"software\"") &&
                    settings.contains("\"hlsMaxHeight\":720") &&
                    settings.contains("\"sidebarWidth\":280") &&
                    settings.contains("\"backgroundPlayOffscreen\":true")
            )

            val srSel = NativeBridge.nativeSmartRouteSelectJson(store, 1L, 0, 0)
            assertTrue("Bad smart route select: $srSel", srSel.contains("\"selectedIndex\":0"))
            val srFail = NativeBridge.nativeSmartRouteFailoverJson(store, 1L, 0)
            assertTrue("Bad smart route failover: $srFail", srFail.contains("\"selectedIndex\":1"))

            val addedCast = NativeBridge.nativeCastAddManualJson(
                store, "Studio Apple TV", "airplay", "192.168.1.40:7000"
            )
            assertTrue("Bad cast device: $addedCast", addedCast.contains("\"protocol\":\"airplay\""))
            val castDisc = NativeBridge.nativeCastDiscoverJson(store, 0)
            assertTrue("Bad cast discover: $castDisc", castDisc.contains("Studio Apple TV"))

            val mcp = NativeBridge.nativeMcpStart(store, 0, false)
            assertNotEquals(0L, mcp)
            try {
                val mcpPort = NativeBridge.nativeMcpPort(mcp)
                assertTrue(mcpPort > 0)
                val endpoint = NativeBridge.nativeMcpEndpointUrl(mcp)
                assertEquals("http://127.0.0.1:$mcpPort/mcp", endpoint)

                NativeBridge.nativeMcpUpdateStatusJson(
                    mcp,
                    """{"isPlaying":true,"activeTab":"video","currentChannelName":"TVB News HD","incomingCodec":"HEVC + AAC","playbackFormat":"MediaCodec Surface 10-bit HDR10"}"""
                )

                val stAfterMcp = NativeBridge.nativeStoreGetSettingsJson(store)
                val tokenMatch = Regex("\"mcpAuthToken\":\"([^\"]+)\"").find(stAfterMcp)
                val mcpToken = tokenMatch?.groupValues?.get(1).orEmpty()
                assertTrue("Expected auto-generated mcpAuthToken in settings: $stAfterMcp", mcpToken.isNotEmpty())

                val conn = URI.create(endpoint).toURL().openConnection() as HttpURLConnection
                conn.requestMethod = "POST"
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/json")
                conn.setRequestProperty("Authorization", "Bearer $mcpToken")
                val reqBody = """{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"playback_play_channel","arguments":{"channel_name":"TVB News"}}}"""
                    .toByteArray(Charsets.UTF_8)
                conn.outputStream.use { it.write(reqBody) }
                assertEquals(200, conn.responseCode)
                val mcpResp = conn.inputStream.use { it.readBytes().toString(Charsets.UTF_8) }
                assertTrue("Unexpected MCP HTTP response: $mcpResp", mcpResp.contains("TVB News HD"))

                val queuedCmds = NativeBridge.nativeMcpPollCommandsJson(mcp)
                assertTrue("Expected queued play_channel command, got $queuedCmds", queuedCmds.contains("\"play_channel\""))
            } finally {
                NativeBridge.nativeMcpStop(mcp)
            }

            val grid = NativeBridge.nativeStoreTvGuideGridJson(store, 0L, null, 0L, 2_000_000_000L, nowTs, 20)
            assertTrue("Bad TV guide grid: $grid", grid.contains("\"programmes\":"))

            val share = NativeBridge.nativeLibraryUpsertShareJson(
                store, """{"name":"NAS","protocol":"webdav","endpointUrl":"http://nas.local/dav"}"""
            )
            assertTrue("Bad share: $share", share.contains("\"protocol\":\"webdav\""))

            val mitem1 = NativeBridge.nativeLibraryImportLocalPathJson(
                store, "/nas/Blade.Runner.2049.2017.2160p.HDR10.TrueHD.mkv", null
            )
            assertTrue("Bad media item: $mitem1", mitem1.contains("Blade Runner 2049"))
            val mitem2 = NativeBridge.nativeLibraryImportLocalPathJson(
                store, "https://vod.example.com/Concert.2026.1080p.m3u8", "Concert HLS"
            )
            assertTrue("Bad m3u8 media item: $mitem2", mitem2.contains("Concert HLS"))

            val searchItems = NativeBridge.nativeLibrarySearchItemsJson(store, "Blade", 20)
            assertTrue("Bad library search: $searchItems", searchItems.contains("Blade Runner 2049"))
            assertEquals(0, NativeBridge.nativeLibrarySetFavorite(store, 1L, true))

            val col = NativeBridge.nativeCollectionsUpsertJson(
                store, """{"name":"HDR Demos","kind":"playlist","shuffleEnabled":true,"loopMode":"all"}"""
            )
            assertTrue("Bad collection: $col", col.contains("\"shuffleEnabled\":true"))
            assertEquals(0, NativeBridge.nativeCollectionsAddItem(store, 1L, "media", 1L))
            val colItems = NativeBridge.nativeCollectionsListItemsJson(store, 1L)
            assertTrue("Bad collection items: $colItems", colItems.contains("\"targetId\":1"))
            assertEquals(0, NativeBridge.nativeCollectionsRemoveItem(store, 1L, "media", 1L))

            assertEquals(0, NativeBridge.nativeLibraryDeleteItem(store, 1L))
            val searchAfterDelete = NativeBridge.nativeLibrarySearchItemsJson(store, "Blade", 20)
            assertEquals("Deleted item leaked in FTS5: $searchAfterDelete", "[]", searchAfterDelete)

            assertEquals(1, NativeBridge.nativeLibraryClearItems(store, 0L))
            val listAfterClear = NativeBridge.nativeLibraryListItemsJson(store, null, 0L, false, false, 50)
            assertEquals("Expected empty library after clear: $listAfterClear", "[]", listAfterClear)
            assertEquals(0, NativeBridge.nativeCollectionsDelete(store, 1L))

            assertEquals(0, NativeBridge.nativeParentalSetPin(store, "2580"))
            assertTrue(NativeBridge.nativeParentalVerifyPin(store, "2580"))
            assertFalse(NativeBridge.nativeParentalVerifyPin(store, "0000"))

            val plugins = NativeBridge.nativePluginsListJson(store)
            assertTrue("Bad plugins: $plugins", plugins.contains("io.ferrite.plugin.opensubtitles"))

            val backup = NativeBridge.nativeStoreExportBackupJson(store)
            assertTrue("Bad backup: $backup", backup.contains("\"formatVersion\":3"))
            val restored = NativeBridge.nativeStoreImportBackupJson(store, backup, true)
            assertTrue("Bad restore: $restored", restored.contains("\"settingsRestored\":true"))
        } finally {
            NativeBridge.nativeStoreClose(store)
        }
    }

    @Test
    fun flvSessionFormatStatsSubtitlesDirectByteBufferAndEngineCapabilities() {
        val session = NativeBridge.nativeSessionCreate("https://x.test/live.flv", 500.0)
        assertNotEquals(0L, session)
        try {
            assertNotEquals(0, NativeBridge.nativeSessionSetFmp4Init(session, byteArrayOf(1, 2, 3)))

            val flvBytes = byteArrayOf(
                'F'.code.toByte(), 'L'.code.toByte(), 'V'.code.toByte(), 0x01, 0x04, 0, 0, 0, 9,
                0, 0, 0, 0,
                8, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0,
                0xAF.toByte(), 0x00, 0x11, 0x90.toByte(),
                0, 0, 0, 15,
                8, 0, 0, 6, 0x00, 0x03, 0xE8.toByte(), 0, 0, 0, 0,
                0xAF.toByte(), 0x01, 0x01, 0x02, 0x03, 0x04,
                0, 0, 0, 17
            )
            assertEquals(0, NativeBridge.nativeSessionPush(session, flvBytes, 0, flvBytes.size))

            val fmtStats = NativeBridge.nativeSessionFormatStatsJson(session, "auto")
            assertTrue(
                "Unexpected format stats JSON: $fmtStats",
                fmtStats.contains("\"incomingAudioCodec\":\"AAC-LC\"") &&
                    fmtStats.contains("\"playbackFormat\":")
            )

            assertEquals(0, NativeBridge.nativeSessionRegisterExternalSubtitle(session, "Chinese SRT", "zh", "srt"))
            val srt = "1\n00:00:02,000 --> 00:00:05,000\nBreaking News Live\n"
            assertEquals(1, NativeBridge.nativeSessionPushSubtitleText(session, srt, 0L))

            val direct = ByteBuffer.allocateDirect(65536).order(ByteOrder.LITTLE_ENDIAN)

            val len1 = NativeBridge.nativeSessionDrainDirect(session, direct)
            assertEquals("Expected 26-byte AUDIO_FORMAT packet", 26, len1)
            assertEquals(NativeBridge.EVENT_AUDIO_FORMAT, direct.getInt(0))

            val len2 = NativeBridge.nativeSessionDrainDirect(session, direct)
            assertEquals("Expected 28-byte AUDIO_SAMPLE packet", 28, len2)
            assertEquals(NativeBridge.EVENT_AUDIO_SAMPLE, direct.getInt(0))

            val len3 = NativeBridge.nativeSessionDrainDirect(session, direct)
            assertTrue("Expected SUBTITLE packet, got $len3", len3 > 28)
            assertEquals(NativeBridge.EVENT_SUBTITLE, direct.getInt(0))
            assertEquals(2_000_000L, direct.getLong(8))
            val txtLen = direct.getInt(24)
            val txtBytes = ByteArray(txtLen)
            direct.position(28)
            direct.get(txtBytes)
            direct.position(0)
            assertEquals("Breaking News Live", String(txtBytes, Charsets.UTF_8))

            assertEquals(0, NativeBridge.nativeSessionDrainDirect(session, direct))

            assertNotEquals(
                0,
                NativeBridge.nativeSessionSetExternalAudioFmp4Init(session, byteArrayOf(1, 2, 3))
            )
            val packedAdts = byteArrayOf(
                0xFF.toByte(), 0xF1.toByte(), 0x4C, 0x80.toByte(), 0x01, 0x7F, 0xFC.toByte(),
                0x21, 0x10, 0x04, 0x60
            )
            NativeBridge.nativeSessionNotifyExternalAudioSegment(session, false)
            assertEquals(
                0,
                NativeBridge.nativeSessionPushExternalAudio(session, packedAdts, 0, packedAdts.size)
            )
            assertEquals(0, NativeBridge.nativeSessionFlushExternalAudio(session))
            val extLen1 = NativeBridge.nativeSessionDrainDirect(session, direct)
            assertTrue("Expected external AUDIO_FORMAT or AUDIO_SAMPLE, got $extLen1", extLen1 >= 24)
            val extType1 = direct.getInt(0)
            if (extType1 == NativeBridge.EVENT_AUDIO_FORMAT) {
                val extLen2 = NativeBridge.nativeSessionDrainDirect(session, direct)
                assertTrue("Expected external AUDIO_SAMPLE after format, got $extLen2", extLen2 >= 24)
                assertEquals(NativeBridge.EVENT_AUDIO_SAMPLE, direct.getInt(0))
            } else {
                assertEquals(NativeBridge.EVENT_AUDIO_SAMPLE, extType1)
            }

            val subTracksJson = NativeBridge.nativeSessionGetSubtitleTracksJson(session)
            assertTrue("Unexpected subtitle tracks: $subTracksJson", subTracksJson.contains("Chinese SRT"))
        } finally {
            NativeBridge.nativeSessionDestroy(session)
        }

        val capsJson = NativeBridge.nativeEngineCapabilitiesJson()
        assertTrue("Missing engineBackend: $capsJson", capsJson.contains("\"engineBackend\""))
        assertTrue("Missing ac4Policy: $capsJson", capsJson.contains("\"ac4Policy\""))
        assertTrue("Missing Symphonia: $capsJson", capsJson.contains("Symphonia"))
    }
}
