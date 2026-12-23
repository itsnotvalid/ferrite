// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Zero-dependency JNI bridge for Android & Android TV (`io.ngjames.ferrite.NativeBridge`)
// and desktop JVM integration tests. Uses standard Java SE / Android ART `JNINativeInterface_`
// function table offsets directly — no external `jni` crate required — and drains demuxed
// Annex-B video + multi-codec audio packets into a reusable `DirectByteBuffer` for zero-GC playback.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::io::ErrorKind;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use ferrite_core::json::{push_json_opt_str, push_json_str};
use ferrite_core::{
    build_xtream_api_urls, CastManager, CastProtocol, CatalogStore, McpServer, SmartRouter,
};
use ferrite_media::{
    parse_hls_manifest, probe_stream, select_best_variant_with_options, AudioTrackInfo,
    ContainerFormat, EngineRoute, HdrPreference, HlsLiveTracker, HlsManifest, IpFamilyPreference,
    LiveRateController, PipelineEvent, StreamFormatStats, SubtitleCue, SubtitleTrackInfo,
    TsMediaSession, UdpEndpoint, VideoCodec,
};

use crate::{
    cast_discover_json_str, parse_subtitle_format_code, serialize_audio_tracks_json,
    serialize_format_stats_json, serialize_hls_subtitles_json, serialize_hls_variants_json,
    serialize_subtitle_tracks_json, smart_route_failover_json_str, smart_route_select_json_str,
    FERRITE_ROUTE_NATIVE_FALLBACK, FERRITE_ROUTE_RUST_FLV, FERRITE_ROUTE_RUST_HLS,
    FERRITE_ROUTE_RUST_MPEG_TS, FERRITE_ROUTE_RUST_UDP_RTP,
};

// Standard JNI primitive & reference types
pub type JNIEnv = *const *const *const c_void;
pub type JClass = *mut c_void;
pub type JObject = *mut c_void;
pub type JString = *mut c_void;
pub type JByteArray = *mut c_void;
pub type JBoolean = u8;
pub type JByte = i8;
pub type JInt = i32;
pub type JLong = i64;
pub type JFloat = f32;
pub type JDouble = f64;
pub type JSize = i32;

const JNI_ABORT: JInt = 2;

// Exact `struct JNINativeInterface_` slot offsets defined by the JVM / Android ART ABI:
const SLOT_NEW_STRING: usize = 163;
const SLOT_GET_STRING_LENGTH: usize = 164;
const SLOT_GET_STRING_CHARS: usize = 165;
const SLOT_RELEASE_STRING_CHARS: usize = 166;
const SLOT_GET_ARRAY_LENGTH: usize = 171;
const SLOT_GET_BYTE_ARRAY_ELEMENTS: usize = 184;
const SLOT_RELEASE_BYTE_ARRAY_ELEMENTS: usize = 192;
const SLOT_GET_DIRECT_BUFFER_ADDRESS: usize = 230;
const SLOT_GET_DIRECT_BUFFER_CAPACITY: usize = 231;

// Binary packet event headers written into `DirectByteBuffer`:
pub const JNI_EVENT_VIDEO_FORMAT: u32 = 1;
pub const JNI_EVENT_VIDEO_SAMPLE: u32 = 2;
pub const JNI_EVENT_AUDIO_FORMAT: u32 = 3;
pub const JNI_EVENT_AUDIO_SAMPLE: u32 = 4;
pub const JNI_EVENT_FALLBACK: u32 = 5;
pub const JNI_EVENT_SUBTITLE: u32 = 6;

unsafe fn jni_fn(env: JNIEnv, slot: usize) -> *const c_void {
    let table = *env;
    *table.add(slot)
}

unsafe fn jni_get_string(env: JNIEnv, jstr: JString) -> Option<String> {
    if env.is_null() || jstr.is_null() {
        return None;
    }
    let len_fn: unsafe extern "C" fn(JNIEnv, JString) -> JSize =
        std::mem::transmute(jni_fn(env, SLOT_GET_STRING_LENGTH));
    let get_fn: unsafe extern "C" fn(JNIEnv, JString, *mut JBoolean) -> *const u16 =
        std::mem::transmute(jni_fn(env, SLOT_GET_STRING_CHARS));
    let rel_fn: unsafe extern "C" fn(JNIEnv, JString, *const u16) =
        std::mem::transmute(jni_fn(env, SLOT_RELEASE_STRING_CHARS));

    let len = len_fn(env, jstr);
    if len <= 0 {
        return Some(String::new());
    }
    let ptr = get_fn(env, jstr, ptr::null_mut());
    if ptr.is_null() {
        return None;
    }
    struct StringCharsGuard {
        env: JNIEnv,
        jstr: JString,
        ptr: *const u16,
        rel_fn: unsafe extern "C" fn(JNIEnv, JString, *const u16),
    }
    impl Drop for StringCharsGuard {
        fn drop(&mut self) {
            unsafe { (self.rel_fn)(self.env, self.jstr, self.ptr) };
        }
    }
    let _guard = StringCharsGuard { env, jstr, ptr, rel_fn };
    let units = slice::from_raw_parts(ptr, len as usize);
    Some(String::from_utf16_lossy(units))
}

unsafe fn jni_new_string(env: JNIEnv, s: &str) -> JString {
    if env.is_null() {
        return ptr::null_mut();
    }
    let new_fn: unsafe extern "C" fn(JNIEnv, *const u16, JSize) -> JString =
        std::mem::transmute(jni_fn(env, SLOT_NEW_STRING));
    let utf16: Vec<u16> = s.encode_utf16().collect();
    let Ok(jsize) = JSize::try_from(utf16.len()) else {
        return ptr::null_mut();
    };
    let ptr = if utf16.is_empty() {
        [].as_ptr()
    } else {
        utf16.as_ptr()
    };
    new_fn(env, ptr, jsize)
}

unsafe fn jni_json_err(env: JNIEnv, msg: &str) -> JString {
    let mut out = String::from("{\"error\":");
    push_json_str(&mut out, msg);
    out.push('}');
    jni_new_string(env, &out)
}

unsafe fn jni_with_byte_array<R>(
    env: JNIEnv,
    arr: JByteArray,
    f: impl FnOnce(&[u8]) -> R,
) -> Option<R> {
    if env.is_null() || arr.is_null() {
        return None;
    }
    let len_fn: unsafe extern "C" fn(JNIEnv, JByteArray) -> JSize =
        std::mem::transmute(jni_fn(env, SLOT_GET_ARRAY_LENGTH));
    let get_fn: unsafe extern "C" fn(JNIEnv, JByteArray, *mut JBoolean) -> *mut JByte =
        std::mem::transmute(jni_fn(env, SLOT_GET_BYTE_ARRAY_ELEMENTS));
    let rel_fn: unsafe extern "C" fn(JNIEnv, JByteArray, *mut JByte, JInt) =
        std::mem::transmute(jni_fn(env, SLOT_RELEASE_BYTE_ARRAY_ELEMENTS));

    let len = len_fn(env, arr);
    if len <= 0 {
        return Some(f(&[]));
    }
    let ptr = get_fn(env, arr, ptr::null_mut());
    if ptr.is_null() {
        return None;
    }
    struct ByteArrayReleaseGuard {
        env: JNIEnv,
        arr: JByteArray,
        ptr: *mut JByte,
        rel_fn: unsafe extern "C" fn(JNIEnv, JByteArray, *mut JByte, JInt),
    }
    impl Drop for ByteArrayReleaseGuard {
        fn drop(&mut self) {
            unsafe { (self.rel_fn)(self.env, self.arr, self.ptr, JNI_ABORT) };
        }
    }
    let _guard = ByteArrayReleaseGuard {
        env,
        arr,
        ptr,
        rel_fn,
    };
    let bytes = slice::from_raw_parts(ptr as *const u8, len as usize);
    Some(f(bytes))
}

unsafe fn jni_direct_buffer_mut<'a>(env: JNIEnv, buf: JObject) -> Option<&'a mut [u8]> {
    if env.is_null() || buf.is_null() {
        return None;
    }
    let addr_fn: unsafe extern "C" fn(JNIEnv, JObject) -> *mut u8 =
        std::mem::transmute(jni_fn(env, SLOT_GET_DIRECT_BUFFER_ADDRESS));
    let cap_fn: unsafe extern "C" fn(JNIEnv, JObject) -> JLong =
        std::mem::transmute(jni_fn(env, SLOT_GET_DIRECT_BUFFER_CAPACITY));

    let ptr = addr_fn(env, buf);
    let cap = cap_fn(env, buf);
    if ptr.is_null() || cap <= 0 {
        return None;
    }
    Some(slice::from_raw_parts_mut(ptr, cap as usize))
}

pub(crate) struct JniStoreBox {
    pub(crate) store: Arc<Mutex<CatalogStore>>,
    router: SmartRouter,
    cast: CastManager,
}

struct JniMcpBox {
    server: Mutex<McpServer>,
}

struct JniHlsBox {
    tracker: Mutex<HlsLiveTracker>,
}

#[derive(Clone, Copy, Default)]
struct JniStatsSnapshot {
    bytes_received: u64,
    ts_packets: u64,
    transport_errors: u64,
    cc_discontinuities: u64,
    video_frames: u64,
    audio_frames: u64,
}

enum JniSessionBackend {
    Push {
        session: Mutex<TsMediaSession>,
    },
    Udp {
        stop_flag: Arc<AtomicBool>,
        stats: Arc<Mutex<JniStatsSnapshot>>,
        tracks: Arc<Mutex<(usize, Vec<AudioTrackInfo>)>>,
        pending_track_select: Arc<Mutex<Option<usize>>>,
        sub_tracks: Arc<Mutex<(Option<usize>, Vec<SubtitleTrackInfo>)>>,
        pending_sub_select: Arc<Mutex<Option<Option<usize>>>>,
        format_stats: Arc<Mutex<StreamFormatStats>>,
        rate_ctrl: Mutex<LiveRateController>,
        worker: Mutex<Option<JoinHandle<()>>>,
    },
}

struct JniMediaSessionBox {
    backend: JniSessionBackend,
    queue: Arc<Mutex<VecDeque<Vec<u8>>>>,
}

const MAX_QUEUED_PACKETS: usize = 4_096;

fn pts_90k_to_us(pts_90k: i64) -> i64 {
    ((pts_90k as i128 * 1_000_000) / 90_000) as i64
}

/// Converts 4-byte big-endian AVCC/HVCC length-prefixed NAL units into Annex-B (`\x00\x00\x00\x01`)
/// directly into `out`, matching Android `MediaCodec` input buffer expectations with identical size.
fn write_avcc_as_annex_b(avcc_hvcc: &[u8], out: &mut Vec<u8>) {
    let mut pos = 0usize;
    while pos + 4 <= avcc_hvcc.len() {
        let nal_len = u32::from_be_bytes([
            avcc_hvcc[pos],
            avcc_hvcc[pos + 1],
            avcc_hvcc[pos + 2],
            avcc_hvcc[pos + 3],
        ]) as usize;
        pos += 4;
        if nal_len == 0 || nal_len > avcc_hvcc.len() - pos {
            break;
        }
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x01]);
        out.extend_from_slice(&avcc_hvcc[pos..pos + nal_len]);
        pos += nal_len;
    }
}

fn serialize_pipeline_events(events: &[PipelineEvent], queue: &Mutex<VecDeque<Vec<u8>>>) {
    if events.is_empty() {
        return;
    }
    let Ok(mut q) = queue.lock() else {
        return;
    };

    for ev in events {
        match ev {
            PipelineEvent::VideoFrame(vf) => {
                let codec_id = vf.codec.ffi_id();

                if let Some(fmt) = &vf.new_format {
                    // Android MediaCodec CSD conventions:
                    // - H.264 (`video/avc`): csd-0 = Annex-B SPS(s), csd-1 = Annex-B PPS(s)
                    // - HEVC (`video/hevc` / `video/dolby-vision`): csd-0 = Annex-B VPS + SPS + PPS
                    // - AV1 (`video/av01`): csd-0 = raw SequenceHeaderOBU (no Annex-B start code!)
                    let mut csd0 = Vec::new();
                    let mut csd1 = Vec::new();
                    match vf.codec {
                        VideoCodec::H264 => {
                            for ps in &fmt.parameter_sets {
                                if let Some(&hdr) = ps.first() {
                                    match hdr & 0x1F {
                                        7 => {
                                            csd0.extend_from_slice(&[0, 0, 0, 1]);
                                            csd0.extend_from_slice(ps);
                                        }
                                        8 => {
                                            csd1.extend_from_slice(&[0, 0, 0, 1]);
                                            csd1.extend_from_slice(ps);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            if csd0.is_empty() {
                                if let Some(sps) = fmt.parameter_sets.first() {
                                    csd0.extend_from_slice(&[0, 0, 0, 1]);
                                    csd0.extend_from_slice(sps);
                                }
                            }
                            if csd1.is_empty() {
                                if let Some(pps) = fmt.parameter_sets.get(1) {
                                    csd1.extend_from_slice(&[0, 0, 0, 1]);
                                    csd1.extend_from_slice(pps);
                                }
                            }
                        }
                        VideoCodec::Hevc => {
                            for ps in &fmt.parameter_sets {
                                csd0.extend_from_slice(&[0, 0, 0, 1]);
                                csd0.extend_from_slice(ps);
                            }
                        }
                        VideoCodec::Av1 => {
                            if let Some(seq_obu) = fmt.parameter_sets.first() {
                                csd0.extend_from_slice(seq_obu);
                            }
                        }
                    }

                    let hdr_id = fmt.hdr_format.ffi_id() & 0x0F;
                    let dv_prof = u32::from(fmt.dolby_vision_profile.unwrap_or(0));
                    let flags = u32::from(fmt.bit_depth)
                        | (if fmt.is_interlaced { 1 << 8 } else { 0 })
                        | (if fmt.colorimetry.full_range { 1 << 9 } else { 0 })
                        | (hdr_id << 12)
                        | (dv_prof << 16);

                    let cta25 = fmt.hdr_static.to_cta861_static_info_25b();
                    let mut pkt = Vec::with_capacity(28 + csd0.len() + csd1.len() + 29);
                    pkt.extend_from_slice(&JNI_EVENT_VIDEO_FORMAT.to_le_bytes());
                    pkt.extend_from_slice(&codec_id.to_le_bytes());
                    pkt.extend_from_slice(&fmt.width.to_le_bytes());
                    pkt.extend_from_slice(&fmt.height.to_le_bytes());
                    pkt.extend_from_slice(&flags.to_le_bytes());
                    pkt.extend_from_slice(&(csd0.len() as u32).to_le_bytes());
                    pkt.extend_from_slice(&(csd1.len() as u32).to_le_bytes());
                    pkt.extend_from_slice(&csd0);
                    pkt.extend_from_slice(&csd1);
                    // Trailing HDR colorimetry & CTA-861.3 Static Metadata Type 0 descriptor
                    pkt.push(fmt.colorimetry.color_primaries);
                    pkt.push(fmt.colorimetry.transfer_characteristics);
                    pkt.push(fmt.colorimetry.matrix_coefficients);
                    if let Some(static_25) = &cta25 {
                        pkt.push(1);
                        pkt.extend_from_slice(static_25);
                    } else {
                        pkt.push(0);
                    }
                    push_bounded(&mut q, pkt);
                }

                let pts_us = pts_90k_to_us(vf.pts_90k);
                let sample_flags: u32 = if vf.is_keyframe { 1 } else { 0 };
                let mut pkt = Vec::with_capacity(24 + vf.avcc_hvcc_data.len());
                pkt.extend_from_slice(&JNI_EVENT_VIDEO_SAMPLE.to_le_bytes());
                pkt.extend_from_slice(&codec_id.to_le_bytes());
                pkt.extend_from_slice(&pts_us.to_le_bytes());
                pkt.extend_from_slice(&sample_flags.to_le_bytes());
                let len_offset = pkt.len();
                pkt.extend_from_slice(&0u32.to_le_bytes());
                let payload_start = pkt.len();
                if vf.codec == VideoCodec::Av1 {
                    pkt.extend_from_slice(&vf.avcc_hvcc_data);
                } else {
                    write_avcc_as_annex_b(&vf.avcc_hvcc_data, &mut pkt);
                }
                let payload_len = (pkt.len() - payload_start) as u32;
                pkt[len_offset..len_offset + 4].copy_from_slice(&payload_len.to_le_bytes());
                push_bounded(&mut q, pkt);
            }
            PipelineEvent::AudioFrame(af) => {
                let codec_id = af.codec.ffi_id();
                if let Some(fmt) = &af.new_format {
                    let csd = &fmt.magic_cookie;
                    let mut pkt = Vec::with_capacity(24 + csd.len());
                    pkt.extend_from_slice(&JNI_EVENT_AUDIO_FORMAT.to_le_bytes());
                    pkt.extend_from_slice(&codec_id.to_le_bytes());
                    pkt.extend_from_slice(&fmt.sample_rate.to_le_bytes());
                    pkt.extend_from_slice(&(fmt.channels as u32).to_le_bytes());
                    pkt.extend_from_slice(&fmt.samples_per_frame.to_le_bytes());
                    pkt.extend_from_slice(&(csd.len() as u32).to_le_bytes());
                    pkt.extend_from_slice(csd);
                    push_bounded(&mut q, pkt);
                }

                let pts_us = pts_90k_to_us(af.pts_90k);
                let payload_len = af.data.len() as u32;
                let mut pkt = Vec::with_capacity(24 + af.data.len());
                pkt.extend_from_slice(&JNI_EVENT_AUDIO_SAMPLE.to_le_bytes());
                pkt.extend_from_slice(&codec_id.to_le_bytes());
                pkt.extend_from_slice(&pts_us.to_le_bytes());
                pkt.extend_from_slice(&af.sample_count.to_le_bytes());
                pkt.extend_from_slice(&payload_len.to_le_bytes());
                pkt.extend_from_slice(&af.data);
                push_bounded(&mut q, pkt);
            }
            PipelineEvent::FallbackToNativePlayer(reason) => {
                let code = reason.as_code_str().as_bytes();
                let mut pkt = Vec::with_capacity(8 + code.len());
                pkt.extend_from_slice(&JNI_EVENT_FALLBACK.to_le_bytes());
                pkt.extend_from_slice(&(code.len() as u32).to_le_bytes());
                pkt.extend_from_slice(code);
                push_bounded(&mut q, pkt);
            }
        }
    }
}

fn serialize_subtitle_cues(cues: &[SubtitleCue], queue: &Mutex<VecDeque<Vec<u8>>>) {
    if cues.is_empty() {
        return;
    }
    let Ok(mut q) = queue.lock() else {
        return;
    };
    for c in cues {
        let format_id = c.format.ffi_id();
        let start_us = pts_90k_to_us(c.start_pts_90k);
        let end_us = pts_90k_to_us(c.end_pts_90k);
        let bytes = c.text.as_bytes();
        let mut pkt = Vec::with_capacity(28 + bytes.len());
        pkt.extend_from_slice(&JNI_EVENT_SUBTITLE.to_le_bytes());
        pkt.extend_from_slice(&format_id.to_le_bytes());
        pkt.extend_from_slice(&start_us.to_le_bytes());
        pkt.extend_from_slice(&end_us.to_le_bytes());
        pkt.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        pkt.extend_from_slice(bytes);
        push_bounded(&mut q, pkt);
    }
}

fn push_bounded(q: &mut VecDeque<Vec<u8>>, pkt: Vec<u8>) {
    if q.len() >= MAX_QUEUED_PACKETS {
        // Never evict format/fallback control packets when trimming old media samples.
        if let Some(idx) = q.iter().position(|p| {
            if p.len() < 4 {
                return true;
            }
            let kind = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            kind == JNI_EVENT_VIDEO_SAMPLE
                || kind == JNI_EVENT_AUDIO_SAMPLE
                || kind == JNI_EVENT_SUBTITLE
        }) {
            q.remove(idx);
        } else {
            q.pop_front();
        }
    }
    q.push_back(pkt);
}

fn snap_stats(session: &TsMediaSession) -> JniStatsSnapshot {
    let ds = session.demux_stats();
    JniStatsSnapshot {
        bytes_received: session.bytes_received(),
        ts_packets: ds.packets_processed,
        transport_errors: ds.transport_errors,
        cc_discontinuities: ds.cc_discontinuities,
        video_frames: session.video_frames_emitted(),
        audio_frames: session.audio_frames_emitted(),
    }
}

// ============================================================================
// JNI Exported Entry Points (`io.ngjames.ferrite.NativeBridge`)
// ============================================================================

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeProbeStream(
    env: JNIEnv,
    _class: JClass,
    url: JString,
    content_type: JString,
    initial_bytes: JByteArray,
) -> JInt {
    catch_unwind(AssertUnwindSafe(|| {
        let url_str = jni_get_string(env, url).unwrap_or_default();
        let ct_str = jni_get_string(env, content_type);
        let route = if initial_bytes.is_null() {
            probe_stream(&url_str, ct_str.as_deref(), &[])
        } else {
            jni_with_byte_array(env, initial_bytes, |b| {
                probe_stream(&url_str, ct_str.as_deref(), b)
            })
            .unwrap_or_else(|| probe_stream(&url_str, ct_str.as_deref(), &[]))
        };
        match route {
            EngineRoute::RustPipeline(ContainerFormat::MpegTs { .. }) => FERRITE_ROUTE_RUST_MPEG_TS,
            EngineRoute::RustPipeline(ContainerFormat::HlsManifest) => FERRITE_ROUTE_RUST_HLS,
            EngineRoute::RustPipeline(ContainerFormat::Flv) => FERRITE_ROUTE_RUST_FLV,
            EngineRoute::RustPipeline(ContainerFormat::UdpRtp) => FERRITE_ROUTE_RUST_UDP_RTP,
            _ => FERRITE_ROUTE_NATIVE_FALLBACK,
        }
    }))
    .unwrap_or(FERRITE_ROUTE_NATIVE_FALLBACK)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreOpen(
    env: JNIEnv,
    _class: JClass,
    db_path: JString,
) -> JLong {
    catch_unwind(AssertUnwindSafe(|| {
        let path_str = jni_get_string(env, db_path)?;
        let store = CatalogStore::open(Path::new(&path_str)).ok()?;
        let boxed = Box::new(JniStoreBox {
            store: Arc::new(Mutex::new(store)),
            router: SmartRouter::new(),
            cast: CastManager::new(),
        });
        Some(Box::into_raw(boxed) as JLong)
    }))
    .ok()
    .flatten()
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreOpenInMemory(
    _env: JNIEnv,
    _class: JClass,
) -> JLong {
    catch_unwind(|| {
        let store = CatalogStore::open_in_memory().ok()?;
        let boxed = Box::new(JniStoreBox {
            store: Arc::new(Mutex::new(store)),
            router: SmartRouter::new(),
            cast: CastManager::new(),
        });
        Some(Box::into_raw(boxed) as JLong)
    })
    .ok()
    .flatten()
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreClose(
    _env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
) {
    if store_handle != 0 {
        let _ = catch_unwind(|| {
            drop(Box::from_raw(store_handle as *mut JniStoreBox));
        });
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeXtreamApiUrlsJson(
    env: JNIEnv,
    _class: JClass,
    server_url: JString,
    username: JString,
    password: JString,
) -> JString {
    catch_unwind(AssertUnwindSafe(|| {
        let srv = jni_get_string(env, server_url).unwrap_or_default();
        let usr = jni_get_string(env, username).unwrap_or_default();
        let pwd = jni_get_string(env, password).unwrap_or_default();
        match build_xtream_api_urls(&srv, &usr, &pwd) {
            Ok((auth, cats, streams, xmltv)) => {
                let mut out = String::from("{\"authUrl\":");
                push_json_str(&mut out, &auth);
                out.push_str(",\"categoriesUrl\":");
                push_json_str(&mut out, &cats);
                out.push_str(",\"liveStreamsUrl\":");
                push_json_str(&mut out, &streams);
                out.push_str(",\"xmltvUrl\":");
                push_json_str(&mut out, &xmltv);
                out.push('}');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_xtream_urls"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreImportPlaylistJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    existing_id: JLong,
    name: JString,
    source_url: JString,
    raw_text: JString,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let name_str = jni_get_string(env, name).unwrap_or_else(|| "Playlist".to_string());
        let src_str = jni_get_string(env, source_url).filter(|s| !s.is_empty());
        let Some(body) = jni_get_string(env, raw_text) else {
            return jni_json_err(env, "empty_playlist");
        };
        let pid = if existing_id > 0 {
            Some(existing_id)
        } else {
            None
        };
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(mut store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        match store.import_playlist_text(pid, &name_str, src_str.as_deref(), &body) {
            Ok(sum) => {
                let mut out = String::new();
                sum.to_json(&mut out);
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_import_playlist"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreImportXtreamJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    existing_id: JLong,
    name: JString,
    server_url: JString,
    username: JString,
    password: JString,
    auth_json: JString,
    categories_json: JString,
    live_streams_json: JString,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let name_str = jni_get_string(env, name).unwrap_or_else(|| "Xtream IPTV".to_string());
        let srv = jni_get_string(env, server_url).unwrap_or_default();
        let usr = jni_get_string(env, username).unwrap_or_default();
        let pwd = jni_get_string(env, password).unwrap_or_default();
        let auth = jni_get_string(env, auth_json).filter(|s| !s.is_empty());
        let cats = jni_get_string(env, categories_json).unwrap_or_else(|| "[]".to_string());
        let Some(streams) = jni_get_string(env, live_streams_json) else {
            return jni_json_err(env, "empty_streams_json");
        };
        let pid = if existing_id > 0 {
            Some(existing_id)
        } else {
            None
        };
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(mut store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        match store.import_xtream_json(
            pid,
            &name_str,
            &srv,
            &usr,
            &pwd,
            auth.as_deref(),
            &cats,
            &streams,
        ) {
            Ok(sum) => {
                let mut out = String::new();
                sum.to_json(&mut out);
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_import_xtream"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreImportEpgBytesJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    epg_bytes: JByteArray,
    retain_from_ts: JLong,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(mut store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        let Some(res) = jni_with_byte_array(env, epg_bytes, |payload| {
            store.import_epg_bytes(payload, retain_from_ts)
        }) else {
            return jni_json_err(env, "empty_epg_bytes");
        };
        match res {
            Ok(sum) => {
                let out = format!(
                    "{{\"channelsParsed\":{},\"programmesImported\":{},\"matchedChannels\":{}}}",
                    sum.channels_parsed, sum.programmes_imported, sum.matched_channels
                );
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_import_epg"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreListPlaylistsJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        match store.list_playlists() {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, p) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    p.to_json(&mut out);
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_list_playlists"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreListGroupsJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    playlist_id: JLong,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        let pid = if playlist_id > 0 { Some(playlist_id) } else { None };
        match store.list_groups(pid) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, g) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"name\":");
                    push_json_str(&mut out, &g.name);
                    out.push_str(",\"channelCount\":");
                    out.push_str(&g.channel_count.to_string());
                    out.push('}');
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_list_groups"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreListChannelsJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    playlist_id: JLong,
    group_name: JString,
    favorites_only: JBoolean,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        let pid = if playlist_id > 0 { Some(playlist_id) } else { None };
        let grp = jni_get_string(env, group_name).filter(|s| !s.is_empty());
        match store.list_channels(pid, grp.as_deref(), favorites_only != 0) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, ch) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    ch.to_json(&mut out);
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_list_channels"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreListChannelsFilteredJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    playlist_id: JLong,
    group_name: JString,
    favorites_only: JBoolean,
    stream_filter: JString,
    search_query: JString,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        let pid = if playlist_id > 0 { Some(playlist_id) } else { None };
        let grp = jni_get_string(env, group_name).filter(|s| !s.is_empty());
        let sfilt = jni_get_string(env, stream_filter).filter(|s| !s.is_empty());
        let sq = jni_get_string(env, search_query).filter(|s| !s.is_empty());
        match store.list_channels_filtered(
            pid,
            grp.as_deref(),
            favorites_only != 0,
            sfilt.as_deref(),
            sq.as_deref(),
            false,
        ) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, ch) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    ch.to_json(&mut out);
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_list_channels_filtered"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreSearchChannelsJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    query: JString,
    limit: JInt,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        let q = jni_get_string(env, query).unwrap_or_default();
        match store.search_channels(&q, limit.max(1) as usize) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, ch) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    ch.to_json(&mut out);
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_search_channels"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreGetStreamsJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    channel_id: JLong,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        match store.get_channel_streams(channel_id) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, s) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"index\":");
                    out.push_str(&i.to_string());
                    out.push_str(",\"url\":");
                    push_json_str(&mut out, &s.url);
                    out.push_str(",\"label\":");
                    push_json_opt_str(&mut out, s.label.as_deref());
                    out.push_str(",\"userAgent\":");
                    push_json_opt_str(&mut out, s.user_agent.as_deref());
                    out.push_str(",\"referer\":");
                    push_json_opt_str(&mut out, s.referer.as_deref());
                    out.push('}');
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_get_streams"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreListNowPlayingJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    playlist_id: JLong,
    now_ts: JLong,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        let pid = if playlist_id > 0 { Some(playlist_id) } else { None };
        match store.list_now_playing(pid, now_ts) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, item) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.to_json(&mut out);
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_now_playing"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreListChannelProgrammesJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    channel_id: JLong,
    from_ts: JLong,
    to_ts: JLong,
    now_ts: JLong,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        match store.list_channel_programmes(channel_id, from_ts, to_ts, now_ts) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, item) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.to_json(&mut out);
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_channel_programmes"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreSearchProgrammesJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    query: JString,
    now_ts: JLong,
    limit: JInt,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        let q = jni_get_string(env, query).unwrap_or_default();
        match store.search_programmes(&q, now_ts, limit.max(1) as usize) {
            Ok(list) => {
                let mut out = String::from("[");
                for (i, item) in list.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.to_json(&mut out);
                }
                out.push(']');
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_search_programmes"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreResolveCatchupUrl(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    channel_id: JLong,
    start_ts: JLong,
    stop_ts: JLong,
    now_ts: JLong,
) -> JString {
    if store_handle == 0 {
        return ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let store = boxed.store.lock().ok()?;
        let url = store
            .resolve_channel_catchup_url(channel_id, start_ts, stop_ts, now_ts)
            .ok()??;
        Some(jni_new_string(env, &url))
    }))
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreSetFavorite(
    _env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    channel_id: JLong,
    is_favorite: JBoolean,
) -> JInt {
    if store_handle == 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return -2;
        };
        if store.set_favorite(channel_id, is_favorite != 0).is_ok() {
            0
        } else {
            -1
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreSetPreferredStream(
    _env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    channel_id: JLong,
    stream_idx: JInt,
) -> JInt {
    if store_handle == 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return -2;
        };
        if store
            .set_preferred_stream(channel_id, stream_idx.max(0) as usize)
            .is_ok()
        {
            0
        } else {
            -1
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreDeletePlaylist(
    _env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    playlist_id: JLong,
) -> JInt {
    if store_handle == 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(mut store) = boxed.store.lock() else {
            return -2;
        };
        if store.delete_playlist(playlist_id).is_ok() {
            0
        } else {
            -1
        }
    }))
    .unwrap_or(-2)
}

// MARK: - HLS Manifest Tracker JNI

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeHlsCreate(
    _env: JNIEnv,
    _class: JClass,
    live_edge_segments: JInt,
) -> JLong {
    catch_unwind(|| {
        let boxed = Box::new(JniHlsBox {
            tracker: Mutex::new(HlsLiveTracker::new(live_edge_segments.max(1) as usize)),
        });
        Box::into_raw(boxed) as JLong
    })
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeHlsIngestJson(
    env: JNIEnv,
    class: JClass,
    hls_handle: JLong,
    manifest_url: JString,
    manifest_text: JString,
    max_bandwidth_bps: JLong,
) -> JString {
    Java_io_ngjames_ferrite_NativeBridge_nativeHlsIngestWithHdrJson(
        env,
        class,
        hls_handle,
        manifest_url,
        manifest_text,
        max_bandwidth_bps,
        ptr::null_mut(),
    )
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeHlsIngestWithHdrJson(
    env: JNIEnv,
    class: JClass,
    hls_handle: JLong,
    manifest_url: JString,
    manifest_text: JString,
    max_bandwidth_bps: JLong,
    hdr_preference: JString,
) -> JString {
    Java_io_ngjames_ferrite_NativeBridge_nativeHlsIngestWithOptionsJson(
        env,
        class,
        hls_handle,
        manifest_url,
        manifest_text,
        max_bandwidth_bps,
        0,
        hdr_preference,
    )
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeHlsIngestWithOptionsJson(
    env: JNIEnv,
    _class: JClass,
    hls_handle: JLong,
    manifest_url: JString,
    manifest_text: JString,
    max_bandwidth_bps: JLong,
    max_height: JInt,
    hdr_preference: JString,
) -> JString {
    if hls_handle == 0 {
        return jni_json_err(env, "null_hls");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(base_url) = jni_get_string(env, manifest_url) else {
            return jni_json_err(env, "invalid_manifest_url");
        };
        let Some(body) = jni_get_string(env, manifest_text) else {
            return jni_json_err(env, "invalid_manifest_text");
        };
        let hdr_pref = jni_get_string(env, hdr_preference)
            .map(|s| HdrPreference::from_code(&s))
            .unwrap_or(HdrPreference::Auto);
        let mh = if max_height > 0 { max_height as u32 } else { 0 };

        match parse_hls_manifest(&base_url, &body) {
            HlsManifest::Master(variants) => {
                let cap = if max_bandwidth_bps > 0 {
                    max_bandwidth_bps as u64
                } else {
                    0
                };
                let best = select_best_variant_with_options(&variants, cap, mh, hdr_pref);
                jni_new_string(env, &crate::hls_variant_json(best))
            }
            HlsManifest::Media(media) => {
                let boxed = &*(hls_handle as *const JniHlsBox);
                let Ok(mut tracker) = boxed.tracker.lock() else {
                    return jni_json_err(env, "hls_poisoned");
                };
                let out = crate::hls_segments_json(&mut tracker, &media);
                drop(tracker);
                jni_new_string(env, &out)
            }
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_hls_ingest"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeHlsParseVariantsJson(
    env: JNIEnv,
    _class: JClass,
    manifest_url: JString,
    manifest_text: JString,
) -> JString {
    catch_unwind(AssertUnwindSafe(|| {
        let base_url = jni_get_string(env, manifest_url).unwrap_or_default();
        let Some(body) = jni_get_string(env, manifest_text) else {
            return jni_new_string(env, "[]");
        };
        jni_new_string(env, &serialize_hls_variants_json(&base_url, &body))
    }))
    .unwrap_or_else(|_| jni_new_string(env, "[]"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeHlsParseSubtitlesJson(
    env: JNIEnv,
    _class: JClass,
    manifest_url: JString,
    manifest_text: JString,
) -> JString {
    catch_unwind(AssertUnwindSafe(|| {
        let base_url = jni_get_string(env, manifest_url).unwrap_or_default();
        let Some(body) = jni_get_string(env, manifest_text) else {
            return jni_new_string(env, "[]");
        };
        jni_new_string(env, &serialize_hls_subtitles_json(&base_url, &body))
    }))
    .unwrap_or_else(|_| jni_new_string(env, "[]"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeHlsDestroy(
    _env: JNIEnv,
    _class: JClass,
    hls_handle: JLong,
) {
    if hls_handle != 0 {
        let _ = catch_unwind(|| {
            drop(Box::from_raw(hls_handle as *mut JniHlsBox));
        });
    }
}

// MARK: - Media Session (Push HTTP-TS / HLS-TS / HTTP-FLV & Native UDP/RTP Socket) JNI

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionCreate(
    env: JNIEnv,
    _class: JClass,
    url: JString,
    target_buffer_ms: JDouble,
) -> JLong {
    catch_unwind(AssertUnwindSafe(|| {
        let url_str = jni_get_string(env, url).unwrap_or_default();
        let boxed = Box::new(JniMediaSessionBox {
            backend: JniSessionBackend::Push {
                session: Mutex::new(TsMediaSession::new(&url_str, target_buffer_ms)),
            },
            queue: Arc::new(Mutex::new(VecDeque::with_capacity(256))),
        });
        Box::into_raw(boxed) as JLong
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionStartUdp(
    env: JNIEnv,
    class: JClass,
    udp_or_rtp_url: JString,
    target_buffer_ms: JDouble,
) -> JLong {
    Java_io_ngjames_ferrite_NativeBridge_nativeSessionStartUdpWithIpStack(
        env,
        class,
        udp_or_rtp_url,
        target_buffer_ms,
        ptr::null_mut(),
    )
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionStartUdpWithIpStack(
    env: JNIEnv,
    _class: JClass,
    udp_or_rtp_url: JString,
    target_buffer_ms: JDouble,
    ip_stack_mode: JString,
) -> JLong {
    catch_unwind(AssertUnwindSafe(|| {
        let url_str = jni_get_string(env, udp_or_rtp_url)?;
        let family = jni_get_string(env, ip_stack_mode)
            .map(|s| IpFamilyPreference::from_code(&s))
            .unwrap_or(IpFamilyPreference::Auto);
        let endpoint = UdpEndpoint::parse_with_family(&url_str, family).ok()?;
        let sock = endpoint.bind_socket().ok()?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Mutex::new(JniStatsSnapshot::default()));
        let tracks = Arc::new(Mutex::new((0usize, Vec::<AudioTrackInfo>::new())));
        let pending_track_select = Arc::new(Mutex::new(None::<usize>));
        let sub_tracks = Arc::new(Mutex::new((Some(0usize), Vec::<SubtitleTrackInfo>::new())));
        let pending_sub_select = Arc::new(Mutex::new(None::<Option<usize>>));
        let format_stats = Arc::new(Mutex::new(StreamFormatStats::default()));
        let queue = Arc::new(Mutex::new(VecDeque::with_capacity(256)));

        let w_stop = Arc::clone(&stop_flag);
        let w_stats = Arc::clone(&stats);
        let w_tracks = Arc::clone(&tracks);
        let w_select = Arc::clone(&pending_track_select);
        let w_sub_tracks = Arc::clone(&sub_tracks);
        let w_sub_select = Arc::clone(&pending_sub_select);
        let w_format_stats = Arc::clone(&format_stats);
        let w_queue = Arc::clone(&queue);

        let worker = thread::Builder::new()
            .name("ferrite-jni-udp".to_string())
            .spawn(move || {
                let mut session = TsMediaSession::new(&url_str, target_buffer_ms);
                let mut recv_buf = [0u8; 65_536];
                while !w_stop.load(Ordering::Relaxed) {
                    if let Ok(mut pending) = w_select.lock() {
                        if let Some(idx) = pending.take() {
                            let _ = session.select_audio_track(idx);
                        }
                    }
                    if let Ok(mut pending_sub) = w_sub_select.lock() {
                        if let Some(sel) = pending_sub.take() {
                            let _ = session.select_subtitle_track(sel);
                        }
                    }
                    match sock.recv(&mut recv_buf) {
                        Ok(n) if n > 0 => {
                            let packet_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                || {
                                    let events = session.push_udp_datagram(&recv_buf[..n]);
                                    let cues = session.drain_subtitles();
                                    serialize_pipeline_events(&events, &w_queue);
                                    serialize_subtitle_cues(&cues, &w_queue);
                                    events
                                },
                            ));
                            let Ok(events) = packet_res else {
                                continue;
                            };
                            if let Ok(mut st) = w_stats.lock() {
                                *st = snap_stats(&session);
                            }
                            if events.iter().any(|ev| matches!(
                                ev,
                                PipelineEvent::VideoFrame(vf) if vf.new_format.is_some()
                            ) || matches!(
                                ev,
                                PipelineEvent::AudioFrame(af) if af.new_format.is_some()
                            )) {
                                if let Ok(mut tel) = w_format_stats.lock() {
                                    *tel = session.format_stats("auto");
                                }
                            }
                            if let Ok(mut tr) = w_tracks.lock() {
                                tr.0 = session.selected_audio_track();
                                if tr.1.len() != session.audio_tracks().len() {
                                    tr.1 = session.audio_tracks().to_vec();
                                }
                            }
                            let subs = session.subtitle_tracks();
                            if let Ok(mut stracks) = w_sub_tracks.lock() {
                                stracks.0 = session.selected_subtitle_track();
                                if stracks.1.len() != subs.len() {
                                    stracks.1 = subs;
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    }
                }
            })
            .ok()?;

        let boxed = Box::new(JniMediaSessionBox {
            backend: JniSessionBackend::Udp {
                stop_flag,
                stats,
                tracks,
                pending_track_select,
                sub_tracks,
                pending_sub_select,
                format_stats,
                rate_ctrl: Mutex::new(LiveRateController::new(target_buffer_ms)),
                worker: Mutex::new(Some(worker)),
            },
            queue,
        });
        Some(Box::into_raw(boxed) as JLong)
    }))
    .ok()
    .flatten()
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionNotifySegment(
    _env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    discontinuity: JBoolean,
) {
    if session_handle == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        if let JniSessionBackend::Push { session } = &boxed.backend {
            if let Ok(mut s) = session.lock() {
                s.notify_segment_boundary(discontinuity != 0);
            }
        }
    }));
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionSetFmp4Init(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    data: JByteArray,
) -> JInt {
    if session_handle == 0 || data.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let JniSessionBackend::Push { session } = &boxed.backend else {
            return -1;
        };
        jni_with_byte_array(env, data, |bytes| {
            let Ok(mut s) = session.lock() else {
                return -2;
            };
            if s.set_fmp4_init(bytes) {
                0
            } else {
                -1
            }
        })
        .unwrap_or(-1)
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionPush(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    chunk: JByteArray,
    offset: JInt,
    length: JInt,
) -> JInt {
    if session_handle == 0 || length < 0 || offset < 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let JniSessionBackend::Push { session } = &boxed.backend else {
            return -1;
        };
        jni_with_byte_array(env, chunk, |bytes| {
            let start = offset as usize;
            let len = length as usize;
            if start.saturating_add(len) > bytes.len() {
                return -1;
            }
            let Ok(mut s) = session.lock() else {
                return -2;
            };
            let events = s.push_chunk(&bytes[start..start + len]);
            let cues = s.drain_subtitles();
            drop(s);
            serialize_pipeline_events(&events, &boxed.queue);
            serialize_subtitle_cues(&cues, &boxed.queue);
            0
        })
        .unwrap_or(-1)
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionFlush(
    _env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
) -> JInt {
    if session_handle == 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let JniSessionBackend::Push { session } = &boxed.backend else {
            return 0;
        };
        let Ok(mut s) = session.lock() else {
            return -2;
        };
        let events = s.flush();
        let cues = s.drain_subtitles();
        drop(s);
        serialize_pipeline_events(&events, &boxed.queue);
        serialize_subtitle_cues(&cues, &boxed.queue);
        0
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionSetExternalAudioFmp4Init(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    data: JByteArray,
) -> JInt {
    if session_handle == 0 || data.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let JniSessionBackend::Push { session } = &boxed.backend else {
            return -1;
        };
        jni_with_byte_array(env, data, |bytes| {
            let Ok(mut s) = session.lock() else {
                return -2;
            };
            if s.set_external_audio_fmp4_init(bytes) {
                0
            } else {
                -1
            }
        })
        .unwrap_or(-1)
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionNotifyExternalAudioSegment(
    _env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    discontinuity: JBoolean,
) {
    if session_handle == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        if let JniSessionBackend::Push { session } = &boxed.backend {
            if let Ok(mut s) = session.lock() {
                s.notify_external_audio_segment(discontinuity != 0);
            }
        }
    }));
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionPushExternalAudio(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    chunk: JByteArray,
    offset: JInt,
    length: JInt,
) -> JInt {
    if session_handle == 0 || length < 0 || offset < 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let JniSessionBackend::Push { session } = &boxed.backend else {
            return -1;
        };
        jni_with_byte_array(env, chunk, |bytes| {
            let start = offset as usize;
            let len = length as usize;
            if start.saturating_add(len) > bytes.len() {
                return -1;
            }
            let Ok(mut s) = session.lock() else {
                return -2;
            };
            let events = s.push_external_audio_chunk(&bytes[start..start + len]);
            drop(s);
            serialize_pipeline_events(&events, &boxed.queue);
            0
        })
        .unwrap_or(-1)
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionFlushExternalAudio(
    _env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
) -> JInt {
    if session_handle == 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let JniSessionBackend::Push { session } = &boxed.backend else {
            return 0;
        };
        let Ok(mut s) = session.lock() else {
            return -2;
        };
        let events = s.flush_external_audio();
        drop(s);
        serialize_pipeline_events(&events, &boxed.queue);
        0
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionDrainDirect(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    direct_buf: JObject,
) -> JInt {
    if session_handle == 0 || direct_buf.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(dst) = jni_direct_buffer_mut(env, direct_buf) else {
            return -1;
        };
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let Ok(mut q) = boxed.queue.lock() else {
            return -2;
        };
        let Some(front) = q.front() else {
            return 0;
        };
        if front.len() > dst.len() {
            let needed = JInt::try_from(front.len()).unwrap_or(JInt::MAX);
            return -needed;
        }
        let pkt = q.pop_front().unwrap();
        dst[..pkt.len()].copy_from_slice(&pkt);
        pkt.len() as JInt
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionRecommendedRate(
    _env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    buffered_ms: JDouble,
    dt_secs: JDouble,
) -> JFloat {
    if session_handle == 0 {
        return 1.0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        match &boxed.backend {
            JniSessionBackend::Push { session } => session
                .lock()
                .map(|mut s| s.compute_recommended_rate(buffered_ms, dt_secs))
                .unwrap_or(1.0),
            JniSessionBackend::Udp { rate_ctrl, .. } => rate_ctrl
                .lock()
                .map(|mut rc| rc.compute_rate(buffered_ms, dt_secs))
                .unwrap_or(1.0),
        }
    }))
    .unwrap_or(1.0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionStatsJson(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
) -> JString {
    if session_handle == 0 {
        return jni_json_err(env, "null_session");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let st = match &boxed.backend {
            JniSessionBackend::Push { session } => session
                .lock()
                .map(|s| snap_stats(&s))
                .unwrap_or_default(),
            JniSessionBackend::Udp { stats, .. } => {
                stats.lock().map(|g| *g).unwrap_or_default()
            }
        };
        let out = format!(
            "{{\"bytesReceived\":{},\"tsPackets\":{},\"transportErrors\":{},\"ccDiscontinuities\":{},\"videoFrames\":{},\"audioFrames\":{}}}",
            st.bytes_received,
            st.ts_packets,
            st.transport_errors,
            st.cc_discontinuities,
            st.video_frames,
            st.audio_frames
        );
        jni_new_string(env, &out)
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_session_stats"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionFormatStatsJson(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    audio_output_mode: JString,
) -> JString {
    if session_handle == 0 {
        return jni_new_string(
            env,
            &serialize_format_stats_json(&StreamFormatStats::default()),
        );
    }
    catch_unwind(AssertUnwindSafe(|| {
        let mode = jni_get_string(env, audio_output_mode).unwrap_or_else(|| "auto".to_string());
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let tel = match &boxed.backend {
            JniSessionBackend::Push { session } => session
                .lock()
                .map(|s| s.format_stats(&mode))
                .unwrap_or_default(),
            JniSessionBackend::Udp { format_stats, .. } => {
                format_stats.lock().map(|g| g.clone()).unwrap_or_default()
            }
        };
        jni_new_string(env, &serialize_format_stats_json(&tel))
    }))
    .unwrap_or_else(|_| {
        jni_new_string(
            env,
            &serialize_format_stats_json(&StreamFormatStats::default()),
        )
    })
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionGetAudioTracksJson(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
) -> JString {
    if session_handle == 0 {
        return jni_new_string(env, "{\"selectedIndex\":0,\"tracks\":[]}");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let json = match &boxed.backend {
            JniSessionBackend::Push { session } => session
                .lock()
                .map(|s| serialize_audio_tracks_json(s.selected_audio_track(), s.audio_tracks()))
                .unwrap_or_else(|_| "{\"selectedIndex\":0,\"tracks\":[]}".to_string()),
            JniSessionBackend::Udp { tracks, .. } => tracks
                .lock()
                .map(|g| serialize_audio_tracks_json(g.0, &g.1))
                .unwrap_or_else(|_| "{\"selectedIndex\":0,\"tracks\":[]}".to_string()),
        };
        jni_new_string(env, &json)
    }))
    .unwrap_or_else(|_| jni_new_string(env, "{\"selectedIndex\":0,\"tracks\":[]}"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionSelectAudioTrack(
    _env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    track_index: JInt,
) -> JInt {
    if session_handle == 0 || track_index < 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let idx = track_index as usize;
        match &boxed.backend {
            JniSessionBackend::Push { session } => session
                .lock()
                .map(|mut s| if s.select_audio_track(idx) { 0 } else { -1 })
                .unwrap_or(-2),
            JniSessionBackend::Udp {
                pending_track_select,
                ..
            } => pending_track_select
                .lock()
                .map(|mut g| {
                    *g = Some(idx);
                    0
                })
                .unwrap_or(-2),
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionGetSubtitleTracksJson(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
) -> JString {
    if session_handle == 0 {
        return jni_new_string(env, "{\"selectedIndex\":-1,\"tracks\":[]}");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let json = match &boxed.backend {
            JniSessionBackend::Push { session } => session
                .lock()
                .map(|s| {
                    let tracks = s.subtitle_tracks();
                    serialize_subtitle_tracks_json(s.selected_subtitle_track(), &tracks)
                })
                .unwrap_or_else(|_| "{\"selectedIndex\":-1,\"tracks\":[]}".to_string()),
            JniSessionBackend::Udp { sub_tracks, .. } => sub_tracks
                .lock()
                .map(|g| serialize_subtitle_tracks_json(g.0, &g.1))
                .unwrap_or_else(|_| "{\"selectedIndex\":-1,\"tracks\":[]}".to_string()),
        };
        jni_new_string(env, &json)
    }))
    .unwrap_or_else(|_| jni_new_string(env, "{\"selectedIndex\":-1,\"tracks\":[]}"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionSelectSubtitleTrack(
    _env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    track_index: JInt,
) -> JInt {
    if session_handle == 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let sel = if track_index < 0 {
            None
        } else {
            Some(track_index as usize)
        };
        match &boxed.backend {
            JniSessionBackend::Push { session } => session
                .lock()
                .map(|mut s| if s.select_subtitle_track(sel) { 0 } else { -1 })
                .unwrap_or(-2),
            JniSessionBackend::Udp {
                pending_sub_select, ..
            } => pending_sub_select
                .lock()
                .map(|mut g| {
                    *g = Some(sel);
                    0
                })
                .unwrap_or(-2),
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionRegisterExternalSubtitle(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    label: JString,
    language: JString,
    format_code: JString,
) -> JInt {
    if session_handle == 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        let lbl = jni_get_string(env, label).unwrap_or_else(|| "Subtitles".to_string());
        let lang = jni_get_string(env, language).filter(|s| !s.is_empty());
        let fmt = jni_get_string(env, format_code)
            .map(|s| parse_subtitle_format_code(&s))
            .unwrap_or(ferrite_media::SubtitleFormat::WebVtt);
        match &boxed.backend {
            JniSessionBackend::Push { session } => session
                .lock()
                .map(|mut s| s.register_external_subtitle_track(&lbl, lang.as_deref(), fmt) as JInt)
                .unwrap_or(-2),
            JniSessionBackend::Udp { .. } => -1,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionPushSubtitleText(
    env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
    raw_utf8: JString,
    base_pts_90k: JLong,
) -> JInt {
    if session_handle == 0 {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(txt) = jni_get_string(env, raw_utf8) else {
            return 0;
        };
        let boxed = &*(session_handle as *const JniMediaSessionBox);
        match &boxed.backend {
            JniSessionBackend::Push { session } => {
                let Ok(mut s) = session.lock() else {
                    return -2;
                };
                let count = s.push_subtitle_text(&txt, base_pts_90k);
                let cues = s.drain_subtitles();
                drop(s);
                serialize_subtitle_cues(&cues, &boxed.queue);
                count as JInt
            }
            JniSessionBackend::Udp { .. } => 0,
        }
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSessionDestroy(
    _env: JNIEnv,
    _class: JClass,
    session_handle: JLong,
) {
    if session_handle != 0 {
        let _ = catch_unwind(|| {
            let boxed = Box::from_raw(session_handle as *mut JniMediaSessionBox);
            if let JniSessionBackend::Udp {
                stop_flag, worker, ..
            } = &boxed.backend
            {
                stop_flag.store(true, Ordering::Relaxed);
                if let Ok(mut w_opt) = worker.lock() {
                    if let Some(w) = w_opt.take() {
                        let _ = w.join();
                    }
                }
            }
        });
    }
}

// MARK: - Persistent App Settings & Embedded MCP Server JNI

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreGetSettingsJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        match store.get_settings() {
            Ok(settings) => {
                let mut out = String::new();
                settings.to_json(&mut out);
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_get_settings"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeStoreUpdateSettingsJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    patch_json: JString,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(patch) = jni_get_string(env, patch_json) else {
            return jni_json_err(env, "empty_patch_json");
        };
        let boxed = &*(store_handle as *const JniStoreBox);
        let Ok(store) = boxed.store.lock() else {
            return jni_json_err(env, "store_poisoned");
        };
        match store.update_settings_json(&patch) {
            Ok(settings) => {
                let mut out = String::new();
                settings.to_json(&mut out);
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e.to_string()),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_update_settings"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeMcpStart(
    _env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    port: JInt,
    allow_lan: JBoolean,
) -> JLong {
    if store_handle == 0 {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed_store = &*(store_handle as *const JniStoreBox);
        let shared = Arc::clone(&boxed_store.store);
        let cast = boxed_store.cast.clone();
        let p = (port.clamp(0, 65535)) as u16;
        let server =
            McpServer::start_with_shared_store_and_cast(shared, cast, p, allow_lan != 0).ok()?;
        let boxed = Box::new(JniMcpBox {
            server: Mutex::new(server),
        });
        Some(Box::into_raw(boxed) as JLong)
    }))
    .ok()
    .flatten()
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeMcpStop(
    _env: JNIEnv,
    _class: JClass,
    mcp_handle: JLong,
) {
    if mcp_handle != 0 {
        let _ = catch_unwind(|| {
            drop(Box::from_raw(mcp_handle as *mut JniMcpBox));
        });
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeMcpPort(
    _env: JNIEnv,
    _class: JClass,
    mcp_handle: JLong,
) -> JInt {
    if mcp_handle == 0 {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(mcp_handle as *const JniMcpBox);
        boxed
            .server
            .lock()
            .map(|s| s.port() as JInt)
            .unwrap_or(0)
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeMcpEndpointUrl(
    env: JNIEnv,
    _class: JClass,
    mcp_handle: JLong,
) -> JString {
    if mcp_handle == 0 {
        return ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(mcp_handle as *const JniMcpBox);
        let url = boxed
            .server
            .lock()
            .map(|s| s.endpoint_url())
            .unwrap_or_default();
        jni_new_string(env, &url)
    }))
    .unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeMcpPollCommandsJson(
    env: JNIEnv,
    _class: JClass,
    mcp_handle: JLong,
) -> JString {
    if mcp_handle == 0 {
        return jni_new_string(env, "[]");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(mcp_handle as *const JniMcpBox);
        let json = boxed
            .server
            .lock()
            .map(|s| s.poll_commands_json())
            .unwrap_or_else(|_| "[]".to_string());
        jni_new_string(env, &json)
    }))
    .unwrap_or_else(|_| jni_new_string(env, "[]"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeMcpUpdateStatusJson(
    env: JNIEnv,
    _class: JClass,
    mcp_handle: JLong,
    status_json: JString,
) {
    if mcp_handle == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(raw) = jni_get_string(env, status_json) {
            let boxed = &*(mcp_handle as *const JniMcpBox);
            if let Ok(srv) = boxed.server.lock() {
                srv.update_player_status_json(&raw);
            }
        }
    }));
}

// MARK: - Smart Routing & AirPlay / DLNA / Google Cast JNI

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSmartRouteSelectJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    channel_id: JLong,
    preferred_idx: JInt,
    timeout_ms: JInt,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        match smart_route_select_json_str(
            &boxed.store,
            &boxed.router,
            channel_id,
            preferred_idx,
            timeout_ms.max(0) as u32,
        ) {
            Ok(json) => jni_new_string(env, &json),
            Err(e) => jni_json_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_smart_route_select"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSmartRouteReport(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    url: JString,
    success: JBoolean,
    latency_ms: JLong,
    used_proxy: JBoolean,
) {
    if store_handle == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(u) = jni_get_string(env, url) {
            let boxed = &*(store_handle as *const JniStoreBox);
            boxed.router.record_route_result(
                &u,
                success != 0,
                latency_ms.max(0) as u64,
                used_proxy != 0,
                "—",
            );
        }
    }));
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeSmartRouteFailoverJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    channel_id: JLong,
    failed_idx: JInt,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        match smart_route_failover_json_str(&boxed.store, &boxed.router, channel_id, failed_idx) {
            Ok(json) => jni_new_string(env, &json),
            Err(e) => jni_json_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_smart_route_failover"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCastDiscoverJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    timeout_ms: JInt,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let boxed = &*(store_handle as *const JniStoreBox);
        let json = cast_discover_json_str(&boxed.store, &boxed.cast, timeout_ms.max(0) as u32);
        jni_new_string(env, &json)
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_cast_discover"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCastAddManualJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    name: JString,
    protocol: JString,
    endpoint: JString,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let nm = jni_get_string(env, name).unwrap_or_default();
        let proto_str = jni_get_string(env, protocol).unwrap_or_else(|| "dlna".to_string());
        let proto = CastProtocol::from_code(&proto_str);
        let Some(ep) = jni_get_string(env, endpoint).filter(|s| !s.trim().is_empty()) else {
            return jni_json_err(env, "empty_cast_endpoint");
        };
        let boxed = &*(store_handle as *const JniStoreBox);
        match boxed.cast.add_manual_device(&nm, proto, &ep, 0) {
            Ok(dev) => {
                let mut out = String::new();
                dev.to_json(&mut out);
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_cast_add_manual"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCastStartJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    device_id: JString,
    stream_url: JString,
    title: JString,
    logo_url: JString,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Some(dev_id) = jni_get_string(env, device_id).filter(|s| !s.trim().is_empty()) else {
            return jni_json_err(env, "empty_device_id");
        };
        let Some(url) = jni_get_string(env, stream_url).filter(|s| !s.trim().is_empty()) else {
            return jni_json_err(env, "empty_stream_url");
        };
        let ttl = jni_get_string(env, title).unwrap_or_else(|| "Ferrite Live Stream".to_string());
        let logo = jni_get_string(env, logo_url).filter(|s| !s.is_empty());
        let boxed = &*(store_handle as *const JniStoreBox);
        match boxed
            .cast
            .cast_stream(&dev_id, &url, &ttl, logo.as_deref())
        {
            Ok(st) => {
                let mut out = String::new();
                st.to_json(&mut out);
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_cast_start"))
}

#[no_mangle]
pub unsafe extern "C" fn Java_io_ngjames_ferrite_NativeBridge_nativeCastControlJson(
    env: JNIEnv,
    _class: JClass,
    store_handle: JLong,
    action: JString,
    volume: JFloat,
) -> JString {
    if store_handle == 0 {
        return jni_json_err(env, "null_store");
    }
    catch_unwind(AssertUnwindSafe(|| {
        let act = jni_get_string(env, action).unwrap_or_else(|| "status".to_string());
        let vol_opt = if volume >= 0.0 { Some(volume) } else { None };
        let boxed = &*(store_handle as *const JniStoreBox);
        match boxed.cast.control(&act, vol_opt) {
            Ok(st) => {
                let mut out = String::new();
                st.to_json(&mut out);
                jni_new_string(env, &out)
            }
            Err(e) => jni_json_err(env, &e),
        }
    }))
    .unwrap_or_else(|_| jni_json_err(env, "panic_in_cast_control"))
}
