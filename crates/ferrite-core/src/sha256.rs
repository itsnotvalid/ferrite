// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Hardware-accelerated SHA-256 and PBKDF2-HMAC-SHA256 hashing backed by the `sha2` crate
//! for salted parental PIN hashing and backup integrity verification.

use sha2::{Digest, Sha256};

const PBKDF2_ITERATIONS: u32 = 100_000;
const PBKDF2_PREFIX: &str = "pbkdf2-sha256$";

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

pub fn sha256_hex(data: &[u8]) -> String {
    bytes_to_hex(&sha256_bytes(data))
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{:02x}", b);
    }
    s
}

fn hex_to_bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let b = hex.as_bytes();
    for i in (0..b.len()).step_by(2) {
        let hi = (b[i] as char).to_digit(16)?;
        let lo = (b[i + 1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

/// Constant-time byte slice equality check to prevent timing side-channels on secrets/hashes.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = sha256_bytes(key);
        k_block[..32].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let iters = iterations.max(1);
    let mut salt_block = Vec::with_capacity(salt.len() + 4);
    salt_block.extend_from_slice(salt);
    salt_block.extend_from_slice(&1u32.to_be_bytes());

    let mut u = hmac_sha256(password, &salt_block);
    let mut dk = u;
    for _ in 1..iters {
        u = hmac_sha256(password, &u);
        for i in 0..32 {
            dk[i] ^= u[i];
        }
    }
    dk
}

fn generate_random_salt_16() -> [u8; 16] {
    let mut salt = [0u8; 16];
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut salt).is_ok() {
                return salt;
            }
        }
    }
    let tok = crate::store::generate_secure_token();
    let digest = sha256_bytes(tok.as_bytes());
    salt.copy_from_slice(&digest[..16]);
    salt
}

/// Hashes a parental PIN using PBKDF2-HMAC-SHA256 with a random 16-byte per-PIN salt.
pub fn hash_parental_pin(pin: &str) -> String {
    let salt = generate_random_salt_16();
    let dk = pbkdf2_hmac_sha256(pin.trim().as_bytes(), &salt, PBKDF2_ITERATIONS);
    format!(
        "{}{}${}${}",
        PBKDF2_PREFIX,
        PBKDF2_ITERATIONS,
        bytes_to_hex(&salt),
        bytes_to_hex(&dk)
    )
}

/// Returns `true` if `stored` is a non-empty legacy single-round SHA-256 PIN hash
/// that should be transparently upgraded to PBKDF2-HMAC-SHA256 after successful verification.
pub fn is_legacy_parental_pin_hash(stored: &str) -> bool {
    let trimmed = stored.trim();
    !trimmed.is_empty() && !trimmed.starts_with(PBKDF2_PREFIX)
}

/// Verifies a parental PIN against either the current PBKDF2-HMAC-SHA256 format or
/// legacy single-round SHA-256 (`ferrite-parental-v3:<pin>`) hashes using constant-time comparison.
pub fn verify_parental_pin_hash(pin: &str, stored: &str) -> bool {
    let stored_trimmed = stored.trim();
    if let Some(rest) = stored_trimmed.strip_prefix(PBKDF2_PREFIX) {
        let mut parts = rest.split('$');
        let (Some(iter_s), Some(salt_hex), Some(hash_hex), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        let Ok(iters) = iter_s.parse::<u32>() else {
            return false;
        };
        if iters == 0 || iters > 5_000_000 {
            return false;
        }
        let (Some(salt), Some(expected)) = (hex_to_bytes(salt_hex), hex_to_bytes(hash_hex)) else {
            return false;
        };
        if expected.len() != 32 {
            return false;
        }
        let computed = pbkdf2_hmac_sha256(pin.trim().as_bytes(), &salt, iters);
        return constant_time_eq(&computed, &expected);
    }
    let legacy = sha256_hex(format!("ferrite-parental-v3:{}", pin.trim()).as_bytes());
    constant_time_eq(legacy.as_bytes(), stored_trimmed.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parental_pin_uses_random_salted_pbkdf2_and_verifies() {
        let h1 = hash_parental_pin("4821");
        let h2 = hash_parental_pin("4821");
        assert!(h1.starts_with("pbkdf2-sha256$100000$"));
        assert_ne!(h1, h2, "each PIN hash must use a fresh random salt");
        assert!(verify_parental_pin_hash("4821", &h1));
        assert!(verify_parental_pin_hash(" 4821 ", &h1));
        assert!(!verify_parental_pin_hash("4822", &h1));
        assert!(!verify_parental_pin_hash("", &h1));
    }

    #[test]
    fn parental_pin_verifies_legacy_sha256_hash_and_rejects_malformed() {
        let legacy = sha256_hex(b"ferrite-parental-v3:1234");
        assert!(verify_parental_pin_hash("1234", &legacy));
        assert!(!verify_parental_pin_hash("0000", &legacy));
        assert!(!verify_parental_pin_hash("1234", "pbkdf2-sha256$0$aa$bb"));
        assert!(!verify_parental_pin_hash("1234", "pbkdf2-sha256$notanumber$aa$bb"));
        assert!(!verify_parental_pin_hash("1234", "pbkdf2-sha256$1000$zz$bb"));
    }

    #[test]
    fn constant_time_eq_checks_length_and_content() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secrex"));
        assert!(!constant_time_eq(b"secret", b"secret1"));
        assert!(constant_time_eq(b"", b""));
    }
}
