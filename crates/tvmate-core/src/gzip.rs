// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::mem::size_of;
use std::ptr;

const Z_OK: c_int = 0;
const Z_STREAM_END: c_int = 1;
const Z_BUF_ERROR: c_int = -5;
const Z_NO_FLUSH: c_int = 0;
/// `32 + 15` enables automatic gzip OR zlib header detection with a 32 KB window.
const WINDOW_BITS_AUTO_GZIP_ZLIB: c_int = 32 + 15;

#[repr(C)]
struct z_stream {
    next_in: *const u8,
    avail_in: c_uint,
    total_in: c_ulong,

    next_out: *mut u8,
    avail_out: c_uint,
    total_out: c_ulong,

    msg: *const c_char,
    state: *mut c_void,

    zalloc: *const c_void,
    zfree: *const c_void,
    opaque: *mut c_void,

    data_type: c_int,
    adler: c_ulong,
    reserved: c_ulong,
}

#[link(name = "z")]
extern "C" {
    fn zlibVersion() -> *const c_char;
    fn inflateInit2_(
        strm: *mut z_stream,
        window_bits: c_int,
        version: *const c_char,
        stream_size: c_int,
    ) -> c_int;
    fn inflate(strm: *mut z_stream, flush: c_int) -> c_int;
    fn inflateEnd(strm: *mut z_stream) -> c_int;
}

/// Returns true if `bytes` begins with the RFC 1952 gzip magic (`0x1F 0x8B`).
pub fn is_gzip_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0x1F && bytes[1] == 0x8B
}

/// Streams decompression of gzip/zlib `compressed` bytes in fixed 64 KB chunks into `on_chunk`,
/// enforcing `max_output_bytes` to prevent zip-bomb memory exhaustion.
/// If `input` is not gzip-compressed, passes `input` directly to `on_chunk` without copying.
pub fn stream_maybe_gzip<F>(
    input: &[u8],
    max_output_bytes: usize,
    mut on_chunk: F,
) -> Result<(), String>
where
    F: FnMut(&[u8]) -> Result<(), String>,
{
    if !is_gzip_bytes(input) {
        return on_chunk(input);
    }

    let mut strm = z_stream {
        next_in: input.as_ptr(),
        avail_in: 0,
        total_in: 0,
        next_out: ptr::null_mut(),
        avail_out: 0,
        total_out: 0,
        msg: ptr::null(),
        state: ptr::null_mut(),
        zalloc: ptr::null(),
        zfree: ptr::null(),
        opaque: ptr::null_mut(),
        data_type: 0,
        adler: 0,
        reserved: 0,
    };

    let init_rc = unsafe {
        inflateInit2_(
            &mut strm,
            WINDOW_BITS_AUTO_GZIP_ZLIB,
            zlibVersion(),
            size_of::<z_stream>() as c_int,
        )
    };
    if init_rc != Z_OK {
        return Err(format!("zlib inflateInit2 failed with code {}", init_rc));
    }

    struct InflateGuard<'a>(&'a mut z_stream);
    impl Drop for InflateGuard<'_> {
        fn drop(&mut self) {
            unsafe {
                inflateEnd(self.0);
            }
        }
    }
    let guard = InflateGuard(&mut strm);

    let mut out_buf = [0u8; 65_536];
    let mut in_offset = 0usize;
    let mut produced_total = 0usize;

    loop {
        if guard.0.avail_in == 0 && in_offset < input.len() {
            let chunk_in = (input.len() - in_offset).min(u32::MAX as usize);
            guard.0.next_in = unsafe { input.as_ptr().add(in_offset) };
            guard.0.avail_in = chunk_in as c_uint;
            in_offset += chunk_in;
        }

        guard.0.next_out = out_buf.as_mut_ptr();
        guard.0.avail_out = out_buf.len() as c_uint;

        let rc = unsafe { inflate(guard.0, Z_NO_FLUSH) };
        let have = out_buf.len() - (guard.0.avail_out as usize);
        if have > 0 {
            produced_total = produced_total.saturating_add(have);
            if produced_total > max_output_bytes {
                return Err("Decompressed EPG exceeds maximum allowed size".to_string());
            }
            on_chunk(&out_buf[..have])?;
        }

        match rc {
            Z_OK => {
                if have == 0 && guard.0.avail_in == 0 && in_offset >= input.len() {
                    break;
                }
            }
            Z_STREAM_END => {
                // Support concatenated multi-member gzip files (common in aggregated XMLTV feeds)
                let consumed_all = guard.0.avail_in == 0 && in_offset >= input.len();
                if consumed_all {
                    break;
                }
                // Re-initialize for next gzip member
                let rem_ptr = guard.0.next_in;
                let rem_avail = guard.0.avail_in;
                unsafe {
                    inflateEnd(guard.0);
                }
                guard.0.next_in = rem_ptr;
                guard.0.avail_in = rem_avail;
                guard.0.state = ptr::null_mut();
                let re_rc = unsafe {
                    inflateInit2_(
                        guard.0,
                        WINDOW_BITS_AUTO_GZIP_ZLIB,
                        zlibVersion(),
                        size_of::<z_stream>() as c_int,
                    )
                };
                if re_rc != Z_OK {
                    break;
                }
            }
            Z_BUF_ERROR if guard.0.avail_in == 0 && in_offset >= input.len() => break,
            err => {
                return Err(format!("Gzip decompression failed (zlib code {})", err));
            }
        }
    }

    Ok(())
}
