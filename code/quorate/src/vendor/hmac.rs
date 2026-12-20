// Adapted from veil 0.12.0 ("TLS from Scratch in Rust", the same author),
// file code/veil/veil/src/hmac.rs, commit 82b8016. Licence: MIT.
// Changes (DECISIONS.md): SHA-256 only (the SHA-384 impl, hmac_sha384 and
// the SHA-384 column of the RFC 4231 test dropped, so sha384.rs is not
// copied); `crate::sha256` is `crate::vendor::sha256`; in the last test,
// two variables are renamed `resumed` and `longer`, and its comment and
// message name no person.
//! HMAC (RFC 2104): a keyed fingerprint. The key is hashed in twice, once
//! inside and once outside, so that nobody without it can make or extend
//! a tag.

use crate::vendor::sha256::Sha256;

/// What HMAC needs from a hash: its block size, and a way to feed it.
pub trait Hash: Clone {
    /// Bytes per block: 64 for SHA-256, 128 for SHA-384.
    const BLOCK: usize;
    fn new() -> Self;
    fn update(&mut self, data: &[u8]);
    fn finish(self) -> Vec<u8>;
}

impl Hash for Sha256 {
    const BLOCK: usize = 64;
    fn new() -> Self {
        Sha256::new()
    }
    fn update(&mut self, data: &[u8]) {
        Sha256::update(self, data)
    }
    fn finish(self) -> Vec<u8> {
        Sha256::finish(self).to_vec()
    }
}

fn digest<H: Hash>(parts: &[&[u8]]) -> Vec<u8> {
    let mut h = H::new();
    for part in parts {
        h.update(part);
    }
    h.finish()
}

/// RFC 2104 section 2:
/// HMAC(K, m) = H((K ^ opad) || H((K ^ ipad) || m)).
pub fn hmac<H: Hash>(key: &[u8], message: &[u8]) -> Vec<u8> {
    // The key fills exactly one block: a long key is hashed first,
    // a short one is followed by zero bytes.
    let mut block = if key.len() > H::BLOCK {
        digest::<H>(&[key])
    } else {
        key.to_vec()
    };
    block.resize(H::BLOCK, 0);
    let inner_key: Vec<u8> = block.iter().map(|b| b ^ 0x36).collect();
    let outer_key: Vec<u8> = block.iter().map(|b| b ^ 0x5c).collect();
    let inner = digest::<H>(&[&inner_key, message]);
    digest::<H>(&[&outer_key, &inner])
}

/// HMAC with SHA-256: a 32-byte tag.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    hmac::<Sha256>(key, message).try_into().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// RFC 4231 section 4: (case, key, data, HMAC-SHA-256)
    fn rfc4231() -> Vec<(u32, Vec<u8>, Vec<u8>, &'static str)> {
        vec![
            (
                1,
                vec![0x0b; 20],
                b"Hi There".to_vec(),
                "b0344c61d8db38535ca8afceaf0bf12b\
                 881dc200c9833da726e9376c2e32cff7",
            ),
            (
                2,
                b"Jefe".to_vec(),
                b"what do ya want for nothing?".to_vec(),
                "5bdcc146bf60754e6a042426089575c7\
                 5a003f089d2739839dec58b964ec3843",
            ),
            (
                3,
                vec![0xaa; 20],
                vec![0xdd; 50],
                "773ea91e36800e46854db8ebd09181a7\
                 2959098b3ef8c122d9635514ced565fe",
            ),
            (
                4,
                unhex("0102030405060708090a0b0c0d0e0f10111213141516171819"),
                vec![0xcd; 50],
                "82558a389a443c0ea4cc819899f2083a\
                 85f0faa3e578f8077a2e3ff46729665b",
            ),
            (
                6, // a 131-byte key: longer than both blocks, hashed first
                vec![0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
                    .to_vec(),
                "60e431591ee0b67f0d8a26aacbf5b77f\
                 8e0bc6213728c5140546040f0ee37f54",
            ),
        ]
    }

    #[test]
    fn rfc4231_cases() {
        for (case, key, data, want256) in rfc4231() {
            assert_eq!(hex(&hmac_sha256(&key, &data)), want256, "case {case}");
        }
    }

    #[test]
    fn length_extension_does_not_carry_over() {
        // Resuming SHA-256 from an HMAC tag gives no tag the receiver
        // accepts: the tag is the outer hash's state, not the inner one's.
        let key = b"k3y!s3cr3t!";
        let m = b"flour=12";
        let tag = hmac_sha256(key, m);
        let glue = crate::vendor::sha256::padding((64 + m.len()) as u64);
        let mut resumed =
            Sha256::resume(&tag, (64 + m.len() + glue.len()) as u64);
        resumed.update(b"&flour=90");
        let longer = [&m[..], &glue, b"&flour=90"].concat();
        assert_ne!(resumed.finish(), hmac_sha256(key, &longer));
    }
}
