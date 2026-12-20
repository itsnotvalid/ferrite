// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

/// Returns true if `bytes` begins with the RFC 1952 gzip magic (`0x1F 0x8B`).
pub fn is_gzip_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0x1F && bytes[1] == 0x8B
}

/// Streams decompression of gzip `input` bytes in fixed 64 KB chunks into `on_chunk`,
/// enforcing `max_output_bytes` to prevent zip-bomb memory exhaustion.
/// - On Unix/Apple/Android (`#[cfg(unix)]`), uses system `zlib` (`-lz`).
/// - On Windows (`#[cfg(windows)]`), uses Ferrite's built-in pure-Rust RFC 1952/1951 streaming
///   decompressor so Windows MSVC builds require zero external C libraries.
pub fn stream_maybe_gzip<F>(
    input: &[u8],
    max_output_bytes: usize,
    on_chunk: F,
) -> Result<(), String>
where
    F: FnMut(&[u8]) -> Result<(), String>,
{
    #[cfg(unix)]
    {
        unix_zlib::stream_maybe_gzip_zlib(input, max_output_bytes, on_chunk)
    }
    #[cfg(not(unix))]
    {
        stream_maybe_gzip_pure_rust(input, max_output_bytes, on_chunk)
    }
}

#[cfg(unix)]
mod unix_zlib {
    use super::is_gzip_bytes;
    use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
    use std::mem::size_of;
    use std::ptr;

    const Z_OK: c_int = 0;
    const Z_STREAM_END: c_int = 1;
    const Z_BUF_ERROR: c_int = -5;
    const Z_NO_FLUSH: c_int = 0;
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

    pub fn stream_maybe_gzip_zlib<F>(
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
                    let consumed_all = guard.0.avail_in == 0 && in_offset >= input.len();
                    if consumed_all {
                        break;
                    }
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
}

// ============================================================================
// Pure-Rust RFC 1952 (Multi-Member GZIP) + RFC 1951 (DEFLATE) Decompressor
// ============================================================================

pub fn stream_maybe_gzip_pure_rust<F>(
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

    let mut pos = 0usize;
    let mut produced_total = 0usize;
    let mut window = vec![0u8; 32_768];
    let mut out_chunk = Vec::with_capacity(65_536);

    while pos < input.len() {
        // Skip trailing zero padding if any after a gzip member
        if input.len() - pos < 10 || input[pos] != 0x1F || input[pos + 1] != 0x8B {
            break;
        }
        if input[pos + 2] != 8 {
            return Err("Unsupported gzip compression method (expected DEFLATE=8)".to_string());
        }
        let flg = input[pos + 3];
        pos += 10;

        // FEXTRA
        if (flg & 0x04) != 0 {
            if pos + 2 > input.len() {
                return Err("Truncated gzip FEXTRA".to_string());
            }
            let xlen = u16::from_le_bytes([input[pos], input[pos + 1]]) as usize;
            pos = pos.saturating_add(2 + xlen);
        }
        // FNAME
        if (flg & 0x08) != 0 {
            while pos < input.len() && input[pos] != 0 {
                pos += 1;
            }
            pos += 1;
        }
        // FCOMMENT
        if (flg & 0x10) != 0 {
            while pos < input.len() && input[pos] != 0 {
                pos += 1;
            }
            pos += 1;
        }
        // FHCRC
        if (flg & 0x02) != 0 {
            pos += 2;
        }
        if pos > input.len() {
            return Err("Truncated gzip header".to_string());
        }

        let mut reader = LsbBitReader::new(&input[pos..]);
        window.fill(0);
        let mut win_pos = 0usize;

        loop {
            let bfinal = reader.read_bits(1)?;
            let btype = reader.read_bits(2)?;

            match btype {
                0 => {
                    reader.align_to_byte();
                    let len = reader.read_u16_le()? as usize;
                    let nlen = reader.read_u16_le()? as usize;
                    if (len ^ 0xFFFF) != nlen {
                        return Err("Corrupt DEFLATE stored block length".to_string());
                    }
                    for _ in 0..len {
                        let b = reader.read_u8()?;
                        emit_byte(
                            b,
                            &mut window,
                            &mut win_pos,
                            &mut out_chunk,
                            &mut produced_total,
                            max_output_bytes,
                            &mut on_chunk,
                        )?;
                    }
                }
                1 | 2 => {
                    let (lit_tree, dist_tree) = if btype == 1 {
                        (HuffTree::fixed_lit_len(), HuffTree::fixed_dist())
                    } else {
                        decode_dynamic_trees(&mut reader)?
                    };

                    loop {
                        let sym = lit_tree.decode(&mut reader)?;
                        if sym < 256 {
                            emit_byte(
                                sym as u8,
                                &mut window,
                                &mut win_pos,
                                &mut out_chunk,
                                &mut produced_total,
                                max_output_bytes,
                                &mut on_chunk,
                            )?;
                        } else if sym == 256 {
                            break;
                        } else {
                            let (base_len, extra_len_bits) = length_code_entry(sym)?;
                            let match_len =
                                base_len + (reader.read_bits(extra_len_bits)? as usize);
                            let dist_sym = dist_tree.decode(&mut reader)?;
                            let (base_dist, extra_dist_bits) = dist_code_entry(dist_sym)?;
                            let match_dist =
                                base_dist + (reader.read_bits(extra_dist_bits)? as usize);
                            if match_dist == 0 || match_dist > 32_768 {
                                return Err("Invalid DEFLATE LZ77 distance".to_string());
                            }

                            for _ in 0..match_len {
                                let src_idx = (win_pos + 32_768 - match_dist) & 32_767;
                                let b = window[src_idx];
                                emit_byte(
                                    b,
                                    &mut window,
                                    &mut win_pos,
                                    &mut out_chunk,
                                    &mut produced_total,
                                    max_output_bytes,
                                    &mut on_chunk,
                                )?;
                            }
                        }
                    }
                }
                _ => return Err("Invalid DEFLATE block type 3".to_string()),
            }

            if bfinal == 1 {
                break;
            }
        }

        if !out_chunk.is_empty() {
            on_chunk(&out_chunk)?;
            out_chunk.clear();
        }

        reader.align_to_byte();
        // Skip 8-byte GZIP trailer (CRC32 + ISIZE)
        pos += reader.bytes_consumed() + 8;
    }

    Ok(())
}

#[inline]
fn emit_byte<F>(
    b: u8,
    window: &mut [u8],
    win_pos: &mut usize,
    out_chunk: &mut Vec<u8>,
    produced_total: &mut usize,
    max_output_bytes: usize,
    on_chunk: &mut F,
) -> Result<(), String>
where
    F: FnMut(&[u8]) -> Result<(), String>,
{
    *produced_total = produced_total.saturating_add(1);
    if *produced_total > max_output_bytes {
        return Err("Decompressed EPG exceeds maximum allowed size".to_string());
    }
    window[*win_pos] = b;
    *win_pos = (*win_pos + 1) & 32_767;
    out_chunk.push(b);
    if out_chunk.len() >= 65_536 {
        on_chunk(out_chunk)?;
        out_chunk.clear();
    }
    Ok(())
}

struct LsbBitReader<'a> {
    data: &'a [u8],
    byte_idx: usize,
    bit_buf: u64,
    bit_cnt: u8,
}

impl<'a> LsbBitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_idx: 0,
            bit_buf: 0,
            bit_cnt: 0,
        }
    }

    #[inline]
    fn ensure_bits(&mut self, needed: u8) {
        while self.bit_cnt < needed && self.byte_idx < self.data.len() {
            self.bit_buf |= (self.data[self.byte_idx] as u64) << self.bit_cnt;
            self.byte_idx += 1;
            self.bit_cnt += 8;
        }
    }

    #[inline]
    fn read_bits(&mut self, count: u8) -> Result<u32, String> {
        if count == 0 {
            return Ok(0);
        }
        self.ensure_bits(count);
        if self.bit_cnt < count {
            return Err("Unexpected EOF in DEFLATE bitstream".to_string());
        }
        let mask = (1u64 << count) - 1;
        let val = (self.bit_buf & mask) as u32;
        self.bit_buf >>= count;
        self.bit_cnt -= count;
        Ok(val)
    }

    fn align_to_byte(&mut self) {
        let drop_bits = self.bit_cnt & 7;
        self.bit_buf >>= drop_bits;
        self.bit_cnt -= drop_bits;
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        Ok(self.read_bits(8)? as u8)
    }

    fn read_u16_le(&mut self) -> Result<u16, String> {
        let lo = self.read_u8()? as u16;
        let hi = self.read_u8()? as u16;
        Ok(lo | (hi << 8))
    }

    fn bytes_consumed(&self) -> usize {
        self.byte_idx - ((self.bit_cnt / 8) as usize)
    }
}

struct HuffTree {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTree {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len as usize >= 16 {
                return Err("Invalid Huffman code length > 15".to_string());
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }

        let mut offsets = [0u16; 16];
        let mut total = 0u16;
        for bits in 1..16 {
            offsets[bits] = total;
            total += counts[bits];
        }

        let mut symbols = vec![0u16; total as usize];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize] as usize;
                symbols[idx] = sym as u16;
                offsets[len as usize] += 1;
            }
        }

        Ok(Self { counts, symbols })
    }

    fn fixed_lit_len() -> Self {
        let mut lens = [0u8; 288];
        lens[0..144].fill(8);
        lens[144..256].fill(9);
        lens[256..280].fill(7);
        lens[280..288].fill(8);
        Self::from_lengths(&lens).unwrap()
    }

    fn fixed_dist() -> Self {
        let lens = [5u8; 32];
        Self::from_lengths(&lens).unwrap()
    }

    #[inline]
    fn decode(&self, reader: &mut LsbBitReader<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..16 {
            code |= reader.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                let sym_idx = (index + (code - first)) as usize;
                return self
                    .symbols
                    .get(sym_idx)
                    .copied()
                    .ok_or_else(|| "Invalid Huffman symbol".to_string());
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("Invalid Huffman code in DEFLATE stream".to_string())
    }
}

fn decode_dynamic_trees(reader: &mut LsbBitReader<'_>) -> Result<(HuffTree, HuffTree), String> {
    let hlit = (reader.read_bits(5)? as usize) + 257;
    let hdist = (reader.read_bits(5)? as usize) + 1;
    let hclen = (reader.read_bits(4)? as usize) + 4;

    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut cl_lens = [0u8; 19];
    for i in 0..hclen {
        cl_lens[CL_ORDER[i]] = reader.read_bits(3)? as u8;
    }
    let cl_tree = HuffTree::from_lengths(&cl_lens)?;

    let total_codes = hlit + hdist;
    let mut lens = Vec::with_capacity(total_codes);
    while lens.len() < total_codes {
        let sym = cl_tree.decode(reader)?;
        match sym {
            0..=15 => lens.push(sym as u8),
            16 => {
                let prev = *lens
                    .last()
                    .ok_or_else(|| "Repeat length with no previous symbol".to_string())?;
                let repeat = (reader.read_bits(2)? as usize) + 3;
                for _ in 0..repeat {
                    lens.push(prev);
                }
            }
            17 => {
                let repeat = (reader.read_bits(3)? as usize) + 3;
                lens.resize(lens.len() + repeat, 0);
            }
            18 => {
                let repeat = (reader.read_bits(7)? as usize) + 11;
                lens.resize(lens.len() + repeat, 0);
            }
            _ => return Err("Invalid code-length Huffman symbol".to_string()),
        }
    }
    lens.truncate(total_codes);

    let lit_tree = HuffTree::from_lengths(&lens[..hlit])?;
    let dist_tree = HuffTree::from_lengths(&lens[hlit..])?;
    Ok((lit_tree, dist_tree))
}

fn length_code_entry(sym: u16) -> Result<(usize, u8), String> {
    const BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    if !(257..=285).contains(&sym) {
        return Err("Invalid DEFLATE length symbol".to_string());
    }
    let idx = (sym - 257) as usize;
    Ok((BASE[idx], EXTRA[idx]))
}

fn dist_code_entry(sym: u16) -> Result<(usize, u8), String> {
    const BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    if sym as usize >= 30 {
        return Err("Invalid DEFLATE distance symbol".to_string());
    }
    let idx = sym as usize;
    Ok((BASE[idx], EXTRA[idx]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_rust_rfc1952_matches_zlib_on_fixed_dynamic_and_multi_member_gzip() {
        let fixed_member: &[u8] = &[0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x03, 0xb3, 0x29, 0x29, 0xb3, 0xb3, 0x49, 0xce, 0x48, 0xcc, 0xcb, 0x4b, 0xcd, 0x51, 0xc8, 0x4c, 0xb1, 0x55, 0xca, 0xc8, 0xd6, 0x33, 0x54, 0xd2, 0xb7, 0xb3, 0xd1, 0x07, 0x4a, 0x00, 0x00, 0xeb, 0xd1, 0x41, 0xa1, 0x1d, 0x00, 0x00, 0x00];
        let dynamic_member: &[u8] = &[0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x03, 0xbd, 0xd9, 0xc1, 0x8e, 0x94, 0x40, 0x10, 0xc6, 0xf1, 0x57, 0xe9, 0x70, 0x35, 0x3a, 0x54, 0xd5, 0x0c, 0xc3, 0x24, 0x0c, 0x1b, 0x8d, 0xbb, 0xf1, 0xe0, 0xc1, 0x83, 0x3e, 0x00, 0x81, 0xde, 0x59, 0x12, 0x06, 0x08, 0x8d, 0xe8, 0xe3, 0x8b, 0x9a, 0x98, 0x3d, 0x78, 0xf8, 0x0e, 0x5f, 0x8a, 0x6b, 0x43, 0x77, 0xfe, 0x27, 0x7e, 0xa9, 0xae, 0x1e, 0x7e, 0xde, 0x87, 0xb0, 0xc5, 0x25, 0xf5, 0xd3, 0x78, 0xcd, 0xe4, 0x5d, 0x9e, 0x85, 0x38, 0xb6, 0x53, 0xd7, 0x8f, 0xb7, 0x6b, 0xf6, 0xed, 0xeb, 0xd3, 0xdb, 0x32, 0x7b, 0xa8, 0xab, 0x75, 0xab, 0xab, 0x79, 0x99, 0x6e, 0x4b, 0x73, 0xbf, 0xc7, 0x90, 0xd6, 0x66, 0x59, 0xaf, 0x99, 0xe6, 0x5a, 0x88, 0x6a, 0x2e, 0x45, 0xbe, 0x3f, 0xe1, 0x4d, 0x5e, 0xe6, 0xfb, 0xd7, 0x69, 0x9d, 0xe6, 0x57, 0x6b, 0xe7, 0xd7, 0x6b, 0xed, 0x4b, 0x33, 0x8e, 0x71, 0xb8, 0x66, 0xed, 0xcb, 0x7e, 0xd0, 0xbe, 0x6d, 0xbf, 0x0e, 0xb1, 0x7e, 0xdc, 0xe2, 0xb8, 0x1f, 0x17, 0x3e, 0xf7, 0x5b, 0x0c, 0x1f, 0x96, 0xa9, 0xe9, 0xda, 0x26, 0xad, 0xe1, 0x71, 0xee, 0xd3, 0xd4, 0xc5, 0x90, 0x57, 0x87, 0xbf, 0xef, 0x55, 0x5d, 0x4c, 0x6d, 0xfd, 0xf4, 0x7d, 0x18, 0xc2, 0xa7, 0x8f, 0xe1, 0x94, 0x3f, 0xcf, 0x29, 0xa4, 0x79, 0x5a, 0xd6, 0x14, 0x9a, 0xb1, 0x0b, 0x63, 0xfc, 0x91, 0x42, 0x3b, 0xed, 0x2d, 0xcd, 0x2d, 0x86, 0xa6, 0x5d, 0xa6, 0x94, 0xc2, 0xfb, 0xd4, 0x37, 0xe1, 0x4b, 0xd3, 0xf6, 0xcf, 0x7d, 0x1b, 0x96, 0x78, 0xdb, 0x2b, 0x7f, 0x6f, 0xf8, 0x67, 0xa7, 0xea, 0xf0, 0x2f, 0x89, 0x5e, 0x27, 0x68, 0x9d, 0xb0, 0xeb, 0xc4, 0xa1, 0x4e, 0xd1, 0x3a, 0x65, 0xd7, 0xa9, 0x43, 0x9d, 0xa1, 0x75, 0xc6, 0xae, 0x33, 0x87, 0xba, 0x23, 0x5a, 0x77, 0x64, 0xd7, 0x1d, 0x1d, 0xea, 0x4e, 0x68, 0xdd, 0x89, 0x5d, 0x77, 0x72, 0xa8, 0x2b, 0xd0, 0xba, 0x82, 0x5d, 0x57, 0x38, 0xd4, 0x9d, 0xd1, 0xba, 0x33, 0xbb, 0xee, 0xec, 0x50, 0x57, 0xa2, 0x75, 0x25, 0xbb, 0xae, 0x74, 0xa8, 0xbb, 0xa0, 0x75, 0x17, 0x76, 0xdd, 0xc5, 0xe3, 0x6f, 0x0e, 0x63, 0x45, 0xe8, 0x5a, 0x11, 0x17, 0xae, 0xe0, 0x5e, 0xe1, 0x83, 0xc5, 0x43, 0x2c, 0x02, 0x93, 0x45, 0xe8, 0x66, 0x11, 0x0f, 0xb4, 0x08, 0xac, 0x16, 0xa1, 0xb3, 0x45, 0x3c, 0xdc, 0x22, 0x30, 0x5c, 0x84, 0x2e, 0x17, 0xf1, 0xa0, 0x8b, 0xc0, 0x76, 0x11, 0x3a, 0x5e, 0xc4, 0x43, 0x2f, 0x02, 0xf3, 0x45, 0xe8, 0x7e, 0x11, 0x0f, 0xc0, 0x08, 0x2c, 0x18, 0xa1, 0x13, 0x46, 0x3c, 0x0c, 0x23, 0x30, 0x62, 0x84, 0xae, 0x18, 0xf1, 0x60, 0x8c, 0xc0, 0x8e, 0x11, 0x3a, 0x64, 0xc4, 0x43, 0x32, 0x0a, 0x4b, 0x46, 0xe9, 0x92, 0x51, 0x0f, 0xc9, 0x28, 0x2c, 0x19, 0xa5, 0x4b, 0x46, 0x5d, 0x66, 0x2f, 0xf8, 0xf0, 0x85, 0x3f, 0x7d, 0xf1, 0x90, 0x8c, 0xc2, 0x92, 0x51, 0xba, 0x64, 0xd4, 0x43, 0x32, 0x0a, 0x4b, 0x46, 0xe9, 0x92, 0x51, 0x0f, 0xc9, 0x28, 0x2c, 0x19, 0xa5, 0x4b, 0x46, 0x3d, 0x24, 0xa3, 0xb0, 0x64, 0x94, 0x2e, 0x19, 0xf5, 0x90, 0x8c, 0xc2, 0x92, 0x51, 0xba, 0x64, 0xd4, 0x43, 0x32, 0x0a, 0x4b, 0x46, 0xe9, 0x92, 0x51, 0x0f, 0xc9, 0x28, 0x2c, 0x19, 0xa5, 0x4b, 0x46, 0x3d, 0x24, 0x63, 0xb0, 0x64, 0x8c, 0x2e, 0x19, 0xf3, 0x90, 0x8c, 0xc1, 0x92, 0x31, 0xba, 0x64, 0xcc, 0x43, 0x32, 0x06, 0x4b, 0xc6, 0xe8, 0x92, 0x31, 0x97, 0x8b, 0x24, 0xfc, 0x26, 0x89, 0x7f, 0x95, 0xe4, 0x21, 0x19, 0x83, 0x25, 0x63, 0x74, 0xc9, 0x98, 0x87, 0x64, 0x0c, 0x96, 0x8c, 0xd1, 0x25, 0x63, 0x1e, 0x92, 0x31, 0x58, 0x32, 0x46, 0x97, 0x8c, 0x79, 0x48, 0xc6, 0x60, 0xc9, 0x18, 0x5d, 0x32, 0xe6, 0x21, 0x19, 0x83, 0x25, 0x63, 0x74, 0xc9, 0x98, 0x87, 0x64, 0x0c, 0x96, 0x8c, 0xd1, 0x25, 0x63, 0xff, 0x95, 0xcc, 0x61, 0xdd, 0xea, 0x5f, 0x43, 0x55, 0x31, 0xf0, 0x39, 0x23, 0x00, 0x00];

        let mut combined = Vec::from(fixed_member);
        combined.extend_from_slice(dynamic_member);

        let mut zlib_out = Vec::new();
        stream_maybe_gzip(&combined, 4 * 1024 * 1024, |chunk| {
            zlib_out.extend_from_slice(chunk);
            Ok(())
        })
        .expect("zlib inflate");

        let mut pure_out = Vec::new();
        stream_maybe_gzip_pure_rust(&combined, 4 * 1024 * 1024, |chunk| {
            pure_out.extend_from_slice(chunk);
            Ok(())
        })
        .expect("pure-rust rfc1952 inflate");

        assert_eq!(pure_out, zlib_out);
        assert!(String::from_utf8(pure_out).unwrap().contains("Evening Live Broadcast Episode 39"));
    }
}
