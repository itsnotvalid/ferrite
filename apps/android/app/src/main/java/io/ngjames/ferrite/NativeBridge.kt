// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite

import java.nio.ByteBuffer

object NativeBridge {
    init {
        System.loadLibrary("ferrite_ffi")
    }

    const val ROUTE_NATIVE_FALLBACK = 0
    const val ROUTE_RUST_MPEG_TS = 1
    const val ROUTE_RUST_HLS = 2
    const val ROUTE_RUST_FLV = 3
    const val ROUTE_RUST_UDP_RTP = 4

    const val VIDEO_CODEC_H264 = 1
    const val VIDEO_CODEC_HEVC = 2
    const val VIDEO_CODEC_AV1 = 3

    const val HDR_FORMAT_SDR = 0
    const val HDR_FORMAT_HLG = 1
    const val HDR_FORMAT_HDR10 = 2
    const val HDR_FORMAT_HDR10_PLUS = 3
    const val HDR_FORMAT_DOLBY_VISION = 4
    const val HDR_FORMAT_HDR_VIVID = 5
    const val HDR_FORMAT_SL_HDR = 6

    const val AUDIO_CODEC_AAC_LC = 1
    const val AUDIO_CODEC_MP2 = 2
    const val AUDIO_CODEC_MP3 = 3
    const val AUDIO_CODEC_AC3 = 4
    const val AUDIO_CODEC_EAC3 = 5
    const val AUDIO_CODEC_EAC3_ATMOS = 6
    const val AUDIO_CODEC_HE_AAC_V1 = 7
    const val AUDIO_CODEC_HE_AAC_V2 = 8
    const val AUDIO_CODEC_AC4 = 9
    const val AUDIO_CODEC_DTS = 10
    const val AUDIO_CODEC_DTS_HD = 11
    const val AUDIO_CODEC_FLAC = 12
    const val AUDIO_CODEC_OPUS = 13
    const val AUDIO_CODEC_LPCM = 14
    const val AUDIO_CODEC_TRUEHD = 15

    const val EVENT_VIDEO_FORMAT = 1
    const val EVENT_VIDEO_SAMPLE = 2
    const val EVENT_AUDIO_FORMAT = 3
    const val EVENT_AUDIO_SAMPLE = 4
    const val EVENT_FALLBACK = 5
    const val EVENT_SUBTITLE = 6

    @JvmStatic external fun nativeProbeStream(url: String, contentType: String?, initialBytes: ByteArray?): Int

    @JvmStatic external fun nativeStoreOpen(dbPath: String): Long
    @JvmStatic external fun nativeStoreOpenInMemory(): Long
    @JvmStatic external fun nativeStoreClose(storeHandle: Long)

    @JvmStatic external fun nativeXtreamApiUrlsJson(serverUrl: String, username: String, password: String): String
    @JvmStatic external fun nativeStoreImportPlaylistJson(
        storeHandle: Long,
        existingId: Long,
        name: String,
        sourceUrl: String?,
        rawText: String
    ): String

    @JvmStatic external fun nativeStoreImportXtreamJson(
        storeHandle: Long,
        existingId: Long,
        name: String,
        serverUrl: String,
        username: String,
        password: String,
        authJson: String?,
        categoriesJson: String,
        liveStreamsJson: String
    ): String

    @JvmStatic external fun nativeStoreImportEpgBytesJson(
        storeHandle: Long,
        epgBytes: ByteArray,
        retainFromTs: Long
    ): String

    @JvmStatic external fun nativeStoreListPlaylistsJson(storeHandle: Long): String
    @JvmStatic external fun nativeStoreListGroupsJson(storeHandle: Long, playlistId: Long): String
    @JvmStatic external fun nativeStoreListChannelsJson(
        storeHandle: Long,
        playlistId: Long,
        groupName: String?,
        favoritesOnly: Boolean
    ): String
    @JvmStatic external fun nativeStoreListChannelsFilteredJson(
        storeHandle: Long,
        playlistId: Long,
        groupName: String?,
        favoritesOnly: Boolean,
        streamFilter: String?,
        searchQuery: String?
    ): String

    @JvmStatic external fun nativeStoreSearchChannelsJson(storeHandle: Long, query: String, limit: Int): String
    @JvmStatic external fun nativeStoreGetStreamsJson(storeHandle: Long, channelId: Long): String
    @JvmStatic external fun nativeStoreListNowPlayingJson(storeHandle: Long, playlistId: Long, nowTs: Long): String
    @JvmStatic external fun nativeStoreListChannelProgrammesJson(
        storeHandle: Long,
        channelId: Long,
        fromTs: Long,
        toTs: Long,
        nowTs: Long
    ): String

    @JvmStatic external fun nativeStoreSearchProgrammesJson(
        storeHandle: Long,
        query: String,
        nowTs: Long,
        limit: Int
    ): String

    @JvmStatic external fun nativeStoreResolveCatchupUrl(
        storeHandle: Long,
        channelId: Long,
        startTs: Long,
        stopTs: Long,
        nowTs: Long
    ): String?

    @JvmStatic external fun nativeStoreSetFavorite(storeHandle: Long, channelId: Long, isFavorite: Boolean): Int
    @JvmStatic external fun nativeStoreSetPreferredStream(storeHandle: Long, channelId: Long, streamIdx: Int): Int
    @JvmStatic external fun nativeStoreDeletePlaylist(storeHandle: Long, playlistId: Long): Int

    @JvmStatic external fun nativeHlsCreate(liveEdgeSegments: Int): Long
    @JvmStatic external fun nativeHlsIngestJson(
        hlsHandle: Long,
        manifestUrl: String,
        manifestText: String,
        maxBandwidthBps: Long
    ): String
    @JvmStatic external fun nativeHlsIngestWithHdrJson(
        hlsHandle: Long,
        manifestUrl: String,
        manifestText: String,
        maxBandwidthBps: Long,
        hdrPreference: String?
    ): String
    @JvmStatic external fun nativeHlsIngestWithOptionsJson(
        hlsHandle: Long,
        manifestUrl: String,
        manifestText: String,
        maxBandwidthBps: Long,
        maxHeight: Int,
        hdrPreference: String?
    ): String
    @JvmStatic external fun nativeHlsParseVariantsJson(
        manifestUrl: String,
        manifestText: String
    ): String
    @JvmStatic external fun nativeHlsParseSubtitlesJson(
        manifestUrl: String,
        manifestText: String
    ): String
    @JvmStatic external fun nativeHlsDestroy(hlsHandle: Long)

    @JvmStatic external fun nativeSessionCreate(url: String, targetBufferMs: Double): Long
    @JvmStatic external fun nativeSessionStartUdp(udpOrRtpUrl: String, targetBufferMs: Double): Long
    @JvmStatic external fun nativeSessionStartUdpWithIpStack(
        udpOrRtpUrl: String,
        targetBufferMs: Double,
        ipStackMode: String?
    ): Long
    @JvmStatic external fun nativeSessionNotifySegment(sessionHandle: Long, discontinuity: Boolean)
    @JvmStatic external fun nativeSessionSetFmp4Init(sessionHandle: Long, data: ByteArray): Int
    @JvmStatic external fun nativeSessionPush(sessionHandle: Long, chunk: ByteArray, offset: Int, length: Int): Int
    @JvmStatic external fun nativeSessionFlush(sessionHandle: Long): Int
    @JvmStatic external fun nativeSessionSetExternalAudioFmp4Init(sessionHandle: Long, data: ByteArray): Int
    @JvmStatic external fun nativeSessionNotifyExternalAudioSegment(sessionHandle: Long, discontinuity: Boolean)
    @JvmStatic external fun nativeSessionPushExternalAudio(sessionHandle: Long, chunk: ByteArray, offset: Int, length: Int): Int
    @JvmStatic external fun nativeSessionFlushExternalAudio(sessionHandle: Long): Int
    @JvmStatic external fun nativeSessionDrainDirect(sessionHandle: Long, directBuf: ByteBuffer): Int
    @JvmStatic external fun nativeSessionRecommendedRate(
        sessionHandle: Long,
        bufferedMs: Double,
        dtSecs: Double
    ): Float
    @JvmStatic external fun nativeSessionStatsJson(sessionHandle: Long): String
    @JvmStatic external fun nativeSessionFormatStatsJson(
        sessionHandle: Long,
        audioOutputMode: String?
    ): String
    @JvmStatic external fun nativeSessionGetAudioTracksJson(sessionHandle: Long): String
    @JvmStatic external fun nativeSessionSelectAudioTrack(sessionHandle: Long, trackIndex: Int): Int
    @JvmStatic external fun nativeSessionGetSubtitleTracksJson(sessionHandle: Long): String
    @JvmStatic external fun nativeSessionSelectSubtitleTrack(sessionHandle: Long, trackIndex: Int): Int
    @JvmStatic external fun nativeSessionRegisterExternalSubtitle(
        sessionHandle: Long,
        label: String,
        language: String?,
        formatCode: String
    ): Int
    @JvmStatic external fun nativeSessionPushSubtitleText(
        sessionHandle: Long,
        rawUtf8: String,
        basePts90k: Long
    ): Int
    @JvmStatic external fun nativeSessionDestroy(sessionHandle: Long)

    @JvmStatic external fun nativeStoreGetSettingsJson(storeHandle: Long): String
    @JvmStatic external fun nativeStoreUpdateSettingsJson(storeHandle: Long, patchJson: String): String
    @JvmStatic external fun nativeMcpStart(storeHandle: Long, port: Int, allowLan: Boolean): Long
    @JvmStatic external fun nativeMcpStop(mcpHandle: Long)
    @JvmStatic external fun nativeMcpPort(mcpHandle: Long): Int
    @JvmStatic external fun nativeMcpEndpointUrl(mcpHandle: Long): String
    @JvmStatic external fun nativeMcpPollCommandsJson(mcpHandle: Long): String
    @JvmStatic external fun nativeMcpUpdateStatusJson(mcpHandle: Long, statusJson: String)

    @JvmStatic external fun nativeSmartRouteSelectJson(
        storeHandle: Long,
        channelId: Long,
        preferredIdx: Int,
        timeoutMs: Int
    ): String
    @JvmStatic external fun nativeSmartRouteReport(
        storeHandle: Long,
        url: String,
        success: Boolean,
        latencyMs: Long,
        usedProxy: Boolean
    )
    @JvmStatic external fun nativeSmartRouteFailoverJson(
        storeHandle: Long,
        channelId: Long,
        failedIdx: Int
    ): String

    @JvmStatic external fun nativeCastDiscoverJson(storeHandle: Long, timeoutMs: Int): String
    @JvmStatic external fun nativeCastAddManualJson(
        storeHandle: Long,
        name: String,
        protocol: String,
        endpoint: String
    ): String
    @JvmStatic external fun nativeCastStartJson(
        storeHandle: Long,
        deviceId: String,
        streamUrl: String,
        title: String,
        logoUrl: String?
    ): String
    @JvmStatic external fun nativeCastControlJson(
        storeHandle: Long,
        action: String,
        volume: Float
    ): String

    // v0.3 Universal Media Player JNI
    @JvmStatic external fun nativeStoreTvGuideGridJson(
        storeHandle: Long, playlistId: Long, groupName: String?, fromTs: Long, toTs: Long, nowTs: Long, maxChannels: Int
    ): String
    @JvmStatic external fun nativeStoreExportBackupJson(storeHandle: Long): String
    @JvmStatic external fun nativeStoreImportBackupJson(storeHandle: Long, rawJson: String, merge: Boolean): String
    @JvmStatic external fun nativeCloudSyncPushJson(storeHandle: Long): String
    @JvmStatic external fun nativeCloudSyncPullJson(storeHandle: Long): String
    @JvmStatic external fun nativeLibraryUpsertShareJson(storeHandle: Long, shareJson: String): String
    @JvmStatic external fun nativeLibraryListSharesJson(storeHandle: Long): String
    @JvmStatic external fun nativeLibraryDeleteShare(storeHandle: Long, shareId: Long): Int
    @JvmStatic external fun nativeLibraryScanShareJson(storeHandle: Long, shareId: Long): String
    @JvmStatic external fun nativeLibraryImportLocalPathJson(storeHandle: Long, pathOrUrl: String, titleHint: String?): String
    @JvmStatic external fun nativeLibraryListItemsJson(
        storeHandle: Long, mediaKind: String?, shareId: Long, continueWatching: Boolean, favoritesOnly: Boolean, limit: Int
    ): String
    @JvmStatic external fun nativeLibrarySearchItemsJson(
        storeHandle: Long, query: String, limit: Int
    ): String
    @JvmStatic external fun nativeLibrarySetFavorite(
        storeHandle: Long, itemId: Long, isFavorite: Boolean
    ): Int
    @JvmStatic external fun nativeLibraryDeleteItem(
        storeHandle: Long, itemId: Long
    ): Int
    @JvmStatic external fun nativeLibraryClearItems(
        storeHandle: Long, shareId: Long
    ): Int
    @JvmStatic external fun nativeLibraryUpdateProgress(
        storeHandle: Long, itemId: Long, positionMs: Long, durationMs: Long, markWatched: Int
    ): Int
    @JvmStatic external fun nativeLibraryEnrichItemJson(storeHandle: Long, itemId: Long): String
    @JvmStatic external fun nativeSubtitlesSearchOpenSubtitlesJson(
        storeHandle: Long, query: String, imdbId: String?, language: String
    ): String
    @JvmStatic external fun nativeSubtitlesDownloadOpenSubtitlesText(storeHandle: Long, idOrUrl: String): String?
    @JvmStatic external fun nativeLibraryResolveSkipSegmentsJson(storeHandle: Long, itemId: Long): String
    @JvmStatic external fun nativeTraktScrobbleJson(
        storeHandle: Long, itemId: Long, action: String, progressPct: Float
    ): String
    @JvmStatic external fun nativeCollectionsListJson(storeHandle: Long): String
    @JvmStatic external fun nativeCollectionsUpsertJson(storeHandle: Long, collectionJson: String): String
    @JvmStatic external fun nativeCollectionsAddItem(
        storeHandle: Long, collectionId: Long, itemKind: String, targetId: Long
    ): Int
    @JvmStatic external fun nativeCollectionsRemoveItem(
        storeHandle: Long, collectionId: Long, itemKind: String, targetId: Long
    ): Int
    @JvmStatic external fun nativeCollectionsListItemsJson(
        storeHandle: Long, collectionId: Long
    ): String
    @JvmStatic external fun nativeCollectionsDelete(
        storeHandle: Long, collectionId: Long
    ): Int
    @JvmStatic external fun nativeParentalSetPin(storeHandle: Long, pin: String): Int
    @JvmStatic external fun nativeParentalVerifyPin(storeHandle: Long, pin: String): Boolean
    @JvmStatic external fun nativeSendToTvDiscoverPeersJson(timeoutMs: Int): String
    @JvmStatic external fun nativeSendToTvPushJson(storeHandle: Long, targetEndpoint: String, payloadJson: String): String
    @JvmStatic external fun nativePluginsListJson(storeHandle: Long): String
    @JvmStatic external fun nativePluginsInstallJson(storeHandle: Long, manifestJson: String): String
    @JvmStatic external fun nativePluginsSetEnabled(storeHandle: Long, identifier: String, enabled: Boolean): Int
    @JvmStatic external fun nativePluginsTriggerJson(
        storeHandle: Long, identifier: String, actionId: String, payloadJson: String
    ): String
    @JvmStatic external fun nativeEngineCapabilitiesJson(): String
}
