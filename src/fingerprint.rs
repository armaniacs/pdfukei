//! Shared canonical hashing helpers for option fingerprints.

use sha2::{Digest, Sha256};

pub(crate) fn digest_str(h: &mut Sha256, s: &str) {
    h.update((s.len() as u64).to_le_bytes());
    h.update(s.as_bytes());
}

pub(crate) fn digest_f64(h: &mut Sha256, v: f64) {
    let norm = if v == 0.0 { 0.0f64 } else { v };
    h.update(norm.to_bits().to_le_bytes());
}

pub(crate) fn digest_bool(h: &mut Sha256, value: bool) {
    h.update([u8::from(value)]);
}

pub(crate) fn finalize(h: Sha256) -> [u8; 32] {
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}
