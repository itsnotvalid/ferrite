// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

#ifndef TVMATE_H
#define TVMATE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Video codec identifiers
#define TVMATE_VIDEO_CODEC_H264 1
#define TVMATE_VIDEO_CODEC_HEVC 2

// Audio codec identifiers
#define TVMATE_AUDIO_CODEC_AAC_LC 1
#define TVMATE_AUDIO_CODEC_MP2    2
#define TVMATE_AUDIO_CODEC_MP3    3
#define TVMATE_AUDIO_CODEC_AC3    4
#define TVMATE_AUDIO_CODEC_EAC3   5

// Probe route codes
#define TVMATE_ROUTE_AVPLAYER_FALLBACK 0
#define TVMATE_ROUTE_RUST_MPEG_TS      1
#define TVMATE_ROUTE_RUST_HLS          2
#define TVMATE_ROUTE_RUST_FLV          3
#define TVMATE_ROUTE_RUST_UDP_RTP      4

typedef struct TvmateStoreHandle TvmateStoreHandle;
typedef struct TvmateMediaSessionHandle TvmateMediaSessionHandle;
typedef struct TvmateHlsSessionHandle TvmateHlsSessionHandle;
typedef struct TvmateUdpSessionHandle TvmateUdpSessionHandle;

typedef struct TvmateDemuxStats {
    uint64_t bytes_received;
    uint64_t ts_packets;
    uint64_t transport_errors;
    uint64_t cc_discontinuities;
    uint64_t video_frames;
    uint64_t audio_frames;
} TvmateDemuxStats;

typedef struct TvmateMediaCallbacks {
    void *user_ctx;

    void (*on_video_format)(
        void *user_ctx,
        uint32_t codec_id,
        uint32_t width,
        uint32_t height,
        uint8_t bit_depth,
        bool is_interlaced,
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
} TvmateMediaCallbacks;

// Memory release for strings returned by tvmate_* functions
void tvmate_string_free(char *ptr);

// Stream Probing
int32_t tvmate_probe_stream(
    const char *url,
    const char *content_type,
    const uint8_t *initial_bytes,
    size_t initial_len
);

// Unified Push-based MPEG-TS / HLS-TS / HTTP-FLV Media Session
TvmateMediaSessionHandle *tvmate_media_session_new(
    const char *url,
    double target_buffer_ms,
    TvmateMediaCallbacks callbacks
);
void tvmate_media_session_notify_segment(
    TvmateMediaSessionHandle *handle,
    bool discontinuity
);
int32_t tvmate_media_session_push(
    TvmateMediaSessionHandle *handle,
    const uint8_t *chunk_ptr,
    size_t chunk_len
);
int32_t tvmate_media_session_push_datagram(
    TvmateMediaSessionHandle *handle,
    const uint8_t *datagram_ptr,
    size_t datagram_len
);
int32_t tvmate_media_session_flush(TvmateMediaSessionHandle *handle);
float tvmate_media_session_recommended_rate(
    TvmateMediaSessionHandle *handle,
    double buffered_ms,
    double dt_secs
);
TvmateDemuxStats tvmate_media_session_stats(const TvmateMediaSessionHandle *handle);
void tvmate_media_session_free(TvmateMediaSessionHandle *handle);

// Native UDP / RTP Multicast & Unicast Socket Session
TvmateUdpSessionHandle *tvmate_udp_session_start(
    const char *udp_or_rtp_url,
    double target_buffer_ms,
    TvmateMediaCallbacks callbacks
);
float tvmate_udp_session_recommended_rate(
    TvmateUdpSessionHandle *handle,
    double buffered_ms,
    double dt_secs
);
TvmateDemuxStats tvmate_udp_session_stats(const TvmateUdpSessionHandle *handle);
void tvmate_udp_session_stop(TvmateUdpSessionHandle *handle);

// HLS Manifest & Sliding-Window Live Segment Session
TvmateHlsSessionHandle *tvmate_hls_session_new(size_t live_edge_segments);
char *tvmate_hls_session_ingest_json(
    TvmateHlsSessionHandle *handle,
    const char *manifest_url,
    const char *manifest_text,
    uint64_t max_bandwidth_bps
);
void tvmate_hls_session_free(TvmateHlsSessionHandle *handle);

// Xtream Codes URL Helper
char *tvmate_xtream_api_urls_json(
    const char *server_url,
    const char *username,
    const char *password
);

// SQLite + FTS5 Catalog & EPG Store
TvmateStoreHandle *tvmate_store_open(const char *db_path);
TvmateStoreHandle *tvmate_store_open_in_memory(void);
void tvmate_store_free(TvmateStoreHandle *store);

char *tvmate_store_import_playlist_json(
    TvmateStoreHandle *store,
    int64_t existing_playlist_id,
    const char *name,
    const char *source_url,
    const char *raw_text
);
char *tvmate_store_import_xtream_json(
    TvmateStoreHandle *store,
    int64_t existing_playlist_id,
    const char *name,
    const char *server_url,
    const char *username,
    const char *password,
    const char *auth_json,
    const char *categories_json,
    const char *live_streams_json
);
char *tvmate_store_import_epg_bytes_json(
    TvmateStoreHandle *store,
    const uint8_t *bytes_ptr,
    size_t bytes_len,
    int64_t retain_from_ts
);

char *tvmate_store_list_playlists_json(TvmateStoreHandle *store);
char *tvmate_store_list_groups_json(TvmateStoreHandle *store, int64_t playlist_id);
char *tvmate_store_list_channels_json(
    TvmateStoreHandle *store,
    int64_t playlist_id,
    const char *group_name,
    bool favorites_only
);
char *tvmate_store_search_channels_json(
    TvmateStoreHandle *store,
    const char *query,
    size_t limit
);
char *tvmate_store_get_streams_json(TvmateStoreHandle *store, int64_t channel_id);

char *tvmate_store_list_now_playing_json(
    TvmateStoreHandle *store,
    int64_t playlist_id,
    int64_t now_ts
);
char *tvmate_store_list_channel_programmes_json(
    TvmateStoreHandle *store,
    int64_t channel_id,
    int64_t from_ts,
    int64_t to_ts,
    int64_t now_ts
);
char *tvmate_store_search_programmes_json(
    TvmateStoreHandle *store,
    const char *query,
    int64_t now_ts,
    size_t limit
);
char *tvmate_store_resolve_catchup_url(
    TvmateStoreHandle *store,
    int64_t channel_id,
    int64_t start_ts,
    int64_t stop_ts,
    int64_t now_ts
);

int32_t tvmate_store_set_favorite(TvmateStoreHandle *store, int64_t channel_id, bool is_favorite);
int32_t tvmate_store_set_preferred_stream(
    TvmateStoreHandle *store,
    int64_t channel_id,
    size_t stream_idx
);
int32_t tvmate_store_delete_playlist(TvmateStoreHandle *store, int64_t playlist_id);

#ifdef __cplusplus
}
#endif

#endif // TVMATE_H
