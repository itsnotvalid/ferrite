// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

/// Removes H.264 / HEVC emulation prevention bytes (`0x00 0x00 0x03` -> `0x00 0x00`)
/// to produce raw RBSP payload for Exp-Golomb header parsing.
pub fn unescape_rbsp(nal_bytes: &[u8], max_bytes: usize) -> Vec<u8> {
    let limit = nal_bytes.len().min(max_bytes);
    let src = &nal_bytes[..limit];
    let mut out = Vec::with_capacity(src.len());
    let mut zero_run = 0usize;

    for &b in src {
        if zero_run >= 2 && b == 0x03 {
            zero_run = 0;
            continue;
        }
        out.push(b);
        if b == 0x00 {
            zero_run += 1;
        } else {
            zero_run = 0;
        }
    }
    out
}

pub struct BitReader<'a> {
    buf: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, bit_pos: 0 }
    }

    pub fn bits_remaining(&self) -> usize {
        (self.buf.len() * 8).saturating_sub(self.bit_pos)
    }

    pub fn skip_bits(&mut self, count: usize) -> Option<()> {
        if self.bits_remaining() < count {
            return None;
        }
        self.bit_pos += count;
        Some(())
    }

    pub fn read_bit(&mut self) -> Option<u8> {
        if self.bits_remaining() < 1 {
            return None;
        }
        let byte_idx = self.bit_pos >> 3;
        let bit_offset = 7 - (self.bit_pos & 7);
        self.bit_pos += 1;
        Some((self.buf[byte_idx] >> bit_offset) & 1)
    }

    pub fn read_bool(&mut self) -> Option<bool> {
        Ok::<bool, ()>(self.read_bit()? != 0).ok()
    }

    pub fn read_bits(&mut self, count: usize) -> Option<u32> {
        if count > 32 || self.bits_remaining() < count {
            return None;
        }
        let mut val = 0u32;
        for _ in 0..count {
            val = (val << 1) | u32::from(self.read_bit()?);
        }
        Some(val)
    }

    /// Reads an unsigned Exp-Golomb coded integer `ue(v)` with overflow protection.
    pub fn read_ue(&mut self) -> Option<u32> {
        let mut leading_zeros = 0usize;
        while self.read_bit()? == 0 {
            leading_zeros += 1;
            if leading_zeros > 31 {
                return None;
            }
        }
        if leading_zeros == 0 {
            return Some(0);
        }
        let suffix = self.read_bits(leading_zeros)?;
        let base = (1u32 << leading_zeros) - 1;
        base.checked_add(suffix)
    }

    /// Reads a signed Exp-Golomb coded integer `se(v)`.
    pub fn read_se(&mut self) -> Option<i32> {
        let code_num = self.read_ue()?;
        let mag = ((code_num as u64 + 1) >> 1) as i64;
        let signed = if (code_num & 1) != 0 { mag } else { -mag };
        i32::try_from(signed).ok()
    }
}
