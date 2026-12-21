// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

#ifndef FERRITE_H
#define FERRITE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Video codec identifiers
#define FERRITE_VIDEO_CODEC_H264 1
#define FERRITE_VIDEO_CODEC_HEVC 2
#define FERRITE_VIDEO_CODEC_AV1  3

// High Dynamic Range (HDR) electro-optical & dynamic metadata format identifiers
#define FERRITE_HDR_FORMAT_SDR          0
#define FERRITE_HDR_FORMAT_HLG          1
#define FERRITE_HDR_FORMAT_HDR10        2
#define FERRITE_HDR_FORMAT_HDR10_PLUS   3
#define FERRITE_HDR_FORMAT_DOLBY_VISION 4
#define FERRITE_HDR_FORMAT_HDR_VIVID    5
#define FERRITE_HDR_FORMAT_SL_HDR       6

// Audio codec identifiers
#define FERRITE_AUDIO_CODEC_AAC_LC     1
#define FERRITE_AUDIO_CODEC_MP2        2
#define FERRITE_AUDIO_CODEC_MP3        3
#define FERRITE_AUDIO_CODEC_AC3        4
#define FERRITE_AUDIO_CODEC_EAC3       5
#define FERRITE_AUDIO_CODEC_EAC3_ATMOS 6
#define FERRITE_AUDIO_CODEC_HE_AAC_V1  7
#define FERRITE_AUDIO_CODEC_HE_AAC_V2  8
#define FERRITE_AUDIO_CODEC_AC4        9
#define FERRITE_AUDIO_CODEC_DTS        10
#define FERRITE_AUDIO_CODEC_DTS_HD     11
#define FERRITE_AUDIO_CODEC_FLAC       12
#define FERRITE_AUDIO_CODEC_OPUS       13
#define FERRITE_AUDIO_CODEC_LPCM       14
#define FERRITE_AUDIO_CODEC_TRUEHD     15

// Probe route codes
#define FERRITE_ROUTE_NATIVE_FALLBACK 0
#define FERRITE_ROUTE_RUST_MPEG_TS      1
#define FERRITE_ROUTE_RUST_HLS          2
#define FERRITE_ROUTE_RUST_FLV          3
#define FERRITE_ROUTE_RUST_UDP_RTP      4

typedef struct FerriteStoreHandle FerriteStoreHandle;
typedef struct FerriteMediaSessionHandle FerriteMediaSessionHandle;
typedef struct FerriteHlsSessionHandle FerriteHlsSessionHandle;
typedef struct FerriteUdpSessionHandle FerriteUdpSessionHandle;
typedef struct FerriteMcpServerHandle FerriteMcpServerHandle;

typedef struct FerriteDemuxStats {
    uint64_t bytes_received;
    uint64_t ts_packets;
    uint64_t transport_errors;
    uint64_t cc_discontinuities;
    uint64_t video_frames;
    uint64_t audio_frames;
} FerriteDemuxStats;

typedef struct FerriteVideoHdrMetadata {
    uint32_t hdr_format;
    uint8_t dolby_vision_profile;
    uint8_t color_primaries;
    uint8_t transfer_characteristics;
    uint8_t matrix_coefficients;
    bool full_range;
    bool has_mdcv;
    uint8_t mdcv_24b[24];
    bool has_cll;
    uint8_t cll_4b[4];
    uint32_t max_mastering_nits;
    uint16_t max_cll;
    uint16_t max_fall;
} FerriteVideoHdrMetadata;

typedef struct FerriteMediaCallbacks {
    void *user_ctx;

    void (*on_video_format)(
        void *user_ctx,
        uint32_t codec_id,
        uint32_t width,
        uint32_t height,
        uint8_t bit_depth,
        bool is_interlaced,
        const FerriteVideoHdrMetadata *hdr_meta,
        const uint8_t *const *param_set_ptrs,
        const size_t *param_set_sizes,
        size_t param_set_count
    );

    void (*on_video_sample)(
        void *user_ctx,
        uint32_t codec_id,
        const uint8_t *avcc_hvcc_ptr,
        size_t avcc_hvcc_len,
        int64_t pts_90k,
        int64_t dts_90k,
        bool is_keyframe
    );

    void (*on_audio_format)(
        void *user_ctx,
        uint32_t codec_id,
        uint32_t sample_rate,
        uint8_t channels,
        uint32_t samples_per_frame,
        const uint8_t *cookie_ptr,
        size_t cookie_len
    );

    void (*on_audio_sample)(
        void *user_ctx,
        uint32_t codec_id,
        const uint8_t *data_ptr,
        size_t data_len,
        int64_t pts_90k,
        uint32_t sample_count
    );

    void (*on_fallback_required)(
        void *user_ctx,
        const char *reason_code
    );
} FerriteMediaCallbacks;

// Memory release for strings returned by ferrite_* functions
void ferrite_string_free(char *ptr);

// Stream Probing
int32_t ferrite_probe_stream(
    const char *url,
    const char *content_type,
    const uint8_t *initial_bytes,
    size_t initial_len
);

// Unified Push-based MPEG-TS / HLS-TS / HTTP-FLV Media Session
FerriteMediaSessionHandle *ferrite_media_session_new(
    const char *url,
    double target_buffer_ms,
    FerriteMediaCallbacks callbacks
);
void ferrite_media_session_notify_segment(
    FerriteMediaSessionHandle *handle,
    bool discontinuity
);
int32_t ferrite_media_session_push(
    FerriteMediaSessionHandle *handle,
    const uint8_t *chunk_ptr,
    size_t chunk_len
);
int32_t ferrite_media_session_push_datagram(
    FerriteMediaSessionHandle *handle,
    const uint8_t *datagram_ptr,
    size_t datagram_len
);
int32_t ferrite_media_session_flush(FerriteMediaSessionHandle *handle);
float ferrite_media_session_recommended_rate(
    FerriteMediaSessionHandle *handle,
    double buffered_ms,
    double dt_secs
);
FerriteDemuxStats ferrite_media_session_stats(const FerriteMediaSessionHandle *handle);
char *ferrite_media_session_audio_tracks_json(const FerriteMediaSessionHandle *handle);
int32_t ferrite_media_session_select_audio_track(
    FerriteMediaSessionHandle *handle,
    size_t track_index
);
char *ferrite_media_session_subtitle_tracks_json(const FerriteMediaSessionHandle *handle);
int32_t ferrite_media_session_select_subtitle_track(
    FerriteMediaSessionHandle *handle,
    int32_t track_index
);
int32_t ferrite_media_session_register_external_subtitle(
    FerriteMediaSessionHandle *handle,
    const char *label,
    const char *language,
    const char *format_code
);
int32_t ferrite_media_session_push_subtitle_text(
    FerriteMediaSessionHandle *handle,
    const char *raw_utf8,
    int64_t base_pts_90k
);
char *ferrite_media_session_poll_subtitles_json(FerriteMediaSessionHandle *handle);
void ferrite_media_session_free(FerriteMediaSessionHandle *handle);

// Native UDP / RTP Multicast & Unicast Socket Session (IPv4 & IPv6)
FerriteUdpSessionHandle *ferrite_udp_session_start(
    const char *udp_or_rtp_url,
    double target_buffer_ms,
    FerriteMediaCallbacks callbacks
);
FerriteUdpSessionHandle *ferrite_udp_session_start_with_ip_stack(
    const char *udp_or_rtp_url,
    double target_buffer_ms,
    const char *ip_stack_mode,
    FerriteMediaCallbacks callbacks
);
float ferrite_udp_session_recommended_rate(
    FerriteUdpSessionHandle *handle,
    double buffered_ms,
    double dt_secs
);
FerriteDemuxStats ferrite_udp_session_stats(const FerriteUdpSessionHandle *handle);
char *ferrite_udp_session_audio_tracks_json(const FerriteUdpSessionHandle *handle);
int32_t ferrite_udp_session_select_audio_track(
    FerriteUdpSessionHandle *handle,
    size_t track_index
);
char *ferrite_udp_session_subtitle_tracks_json(const FerriteUdpSessionHandle *handle);
int32_t ferrite_udp_session_select_subtitle_track(
    FerriteUdpSessionHandle *handle,
    int32_t track_index
);
char *ferrite_udp_session_poll_subtitles_json(FerriteUdpSessionHandle *handle);
void ferrite_udp_session_stop(FerriteUdpSessionHandle *handle);

// HLS Manifest & Sliding-Window Live Segment Session
FerriteHlsSessionHandle *ferrite_hls_session_new(size_t live_edge_segments);
char *ferrite_hls_session_ingest_json(
    FerriteHlsSessionHandle *handle,
    const char *manifest_url,
    const char *manifest_text,
    uint64_t max_bandwidth_bps
);
char *ferrite_hls_session_ingest_with_hdr_json(
    FerriteHlsSessionHandle *handle,
    const char *manifest_url,
    const char *manifest_text,
    uint64_t max_bandwidth_bps,
    const char *hdr_preference
);
char *ferrite_hls_parse_subtitles_json(
    const char *manifest_url,
    const char *manifest_text
);
void ferrite_hls_session_free(FerriteHlsSessionHandle *handle);

// Xtream Codes URL Helper
char *ferrite_xtream_api_urls_json(
    const char *server_url,
    const char *username,
    const char *password
);

// SQLite + FTS5 Catalog & EPG Store
FerriteStoreHandle *ferrite_store_open(const char *db_path);
FerriteStoreHandle *ferrite_store_open_in_memory(void);
void ferrite_store_free(FerriteStoreHandle *store);

char *ferrite_store_import_playlist_json(
    FerriteStoreHandle *store,
    int64_t existing_playlist_id,
    const char *name,
    const char *source_url,
    const char *raw_text
);
char *ferrite_store_import_xtream_json(
    FerriteStoreHandle *store,
    int64_t existing_playlist_id,
    const char *name,
    const char *server_url,
    const char *username,
    const char *password,
    const char *auth_json,
    const char *categories_json,
    const char *live_streams_json
);
char *ferrite_store_import_epg_bytes_json(
    FerriteStoreHandle *store,
    const uint8_t *bytes_ptr,
    size_t bytes_len,
    int64_t retain_from_ts
);

char *ferrite_store_list_playlists_json(FerriteStoreHandle *store);
char *ferrite_store_list_groups_json(FerriteStoreHandle *store, int64_t playlist_id);
char *ferrite_store_list_channels_json(
    FerriteStoreHandle *store,
    int64_t playlist_id,
    const char *group_name,
    bool favorites_only
);
char *ferrite_store_search_channels_json(
    FerriteStoreHandle *store,
    const char *query,
    size_t limit
);
char *ferrite_store_get_streams_json(FerriteStoreHandle *store, int64_t channel_id);

char *ferrite_store_list_now_playing_json(
    FerriteStoreHandle *store,
    int64_t playlist_id,
    int64_t now_ts
);
char *ferrite_store_list_channel_programmes_json(
    FerriteStoreHandle *store,
    int64_t channel_id,
    int64_t from_ts,
    int64_t to_ts,
    int64_t now_ts
);
char *ferrite_store_search_programmes_json(
    FerriteStoreHandle *store,
    const char *query,
    int64_t now_ts,
    size_t limit
);
char *ferrite_store_resolve_catchup_url(
    FerriteStoreHandle *store,
    int64_t channel_id,
    int64_t start_ts,
    int64_t stop_ts,
    int64_t now_ts
);

int32_t ferrite_store_set_favorite(FerriteStoreHandle *store, int64_t channel_id, bool is_favorite);
int32_t ferrite_store_set_preferred_stream(
    FerriteStoreHandle *store,
    int64_t channel_id,
    size_t stream_idx
);
int32_t ferrite_store_delete_playlist(FerriteStoreHandle *store, int64_t playlist_id);

// Persistent Application Settings & Extended Channel CRUD
char *ferrite_store_get_settings_json(FerriteStoreHandle *store);
char *ferrite_store_update_settings_json(FerriteStoreHandle *store, const char *patch_json);
char *ferrite_store_add_channel_json(
    FerriteStoreHandle *store,
    int64_t playlist_id,
    const char *name,
    const char *group_name,
    const char *stream_url,
    const char *logo_url,
    const char *tvg_id
);
char *ferrite_store_update_channel_json(
    FerriteStoreHandle *store,
    int64_t channel_id,
    const char *patch_json
);
int32_t ferrite_store_delete_channel(FerriteStoreHandle *store, int64_t channel_id);

// Embedded Model Context Protocol (MCP) Server & CLI `--mcp-stdio` Bridge
int32_t ferrite_mcp_run_stdio_proxy(const char *host, uint16_t port);
FerriteMcpServerHandle *ferrite_mcp_server_start(
    FerriteStoreHandle *store,
    uint16_t port,
    bool allow_lan
);
void ferrite_mcp_server_stop(FerriteMcpServerHandle *mcp);
uint16_t ferrite_mcp_server_port(const FerriteMcpServerHandle *mcp);
char *ferrite_mcp_server_endpoint_url(const FerriteMcpServerHandle *mcp);
char *ferrite_mcp_server_poll_commands_json(FerriteMcpServerHandle *mcp);
void ferrite_mcp_server_update_status_json(
    FerriteMcpServerHandle *mcp,
    const char *status_json
);

// Dual-Stack IPv4/IPv6 Smart Route Probing, Split-Proxy Selection & Failover
char *ferrite_smart_route_select_json(
    FerriteStoreHandle *store,
    int64_t channel_id,
    int32_t preferred_idx,
    uint32_t timeout_ms
);
void ferrite_smart_route_report(
    FerriteStoreHandle *store,
    const char *url,
    bool success,
    uint64_t latency_ms,
    bool used_proxy
);
char *ferrite_smart_route_failover_json(
    FerriteStoreHandle *store,
    int64_t channel_id,
    int32_t failed_idx
);

// AirPlay, DLNA / UPnP AVTransport & Google Cast Discovery and Remote Playback Control
char *ferrite_cast_discover_json(
    FerriteStoreHandle *store,
    uint32_t timeout_ms
);
char *ferrite_cast_add_manual_json(
    FerriteStoreHandle *store,
    const char *name,
    const char *protocol,
    const char *endpoint
);
char *ferrite_cast_start_json(
    FerriteStoreHandle *store,
    const char *device_id,
    const char *stream_url,
    const char *title,
    const char *logo_url
);
char *ferrite_cast_control_json(
    FerriteStoreHandle *store,
    const char *action,
    float volume
);

#ifdef __cplusplus
}
#endif

#endif // FERRITE_H
