// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

//! Hardware-accelerated SHA-256 hashing backed by the `sha2` crate for salted parental PIN
//! hashing and backup integrity verification.

use sha2::{Digest, Sha256};

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256_bytes(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{:02x}", b);
    }
    s
}

pub fn hash_parental_pin(pin: &str) -> String {
    let salted = format!("ferrite-parental-v3:{}", pin.trim());
    sha256_hex(salted.as_bytes())
}
