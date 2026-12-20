//! Chapter 10: who sent this? Every pair of shops shares a secret key, and
//! every message between them carries a tag: HMAC-SHA-256 of the message
//! under the pair's key (the copied `vendor::hmac`). A shop that gets a
//! message from Gary works the tag out again with the key it shares with
//! Gary; a different answer means the message was not made by Gary's shop
//! as it stands, and it is dropped (Castro and Liskov, 1999, §5.2: PBFT
//! authenticates its normal-case messages this way, with one tag for each
//! receiver).
//!
//! A tag proves who sent a message and that nothing in it changed on the
//! way. It proves nothing about the truth of what it says: Gary can tag a
//! stock count that is wrong.

use std::collections::BTreeMap;

use crate::node::NodeId;
use crate::rng::Stream;
use crate::vendor::hmac::hmac_sha256;
use crate::vendor::sha256::sha256;

/// A key, or a tag: 32 bytes.
pub type Bytes32 = [u8; 32];

/// A pair's name, the two shops in name order: "alan+ruth".
pub fn pair(a: &str, b: &str) -> String {
    if a <= b {
        format!("{a}+{b}")
    } else {
        format!("{b}+{a}")
    }
}

/// The key a pair of shops shares. In the story the two owners agreed it
/// in person; in the simulator it comes from the run's seed and the pair's
/// name, and each shop is handed only the keys of its own pairs.
pub fn pair_key(seed: &str, a: &str, b: &str) -> Bytes32 {
    let mut rng = Stream::new(seed, &format!("key/{}", pair(a, b)));
    let mut key = [0u8; 32];
    for part in key.chunks_mut(8) {
        part.copy_from_slice(&rng.next_u64().to_be_bytes());
    }
    key
}

/// One shop's keys: one for each other shop.
#[derive(Clone, Debug)]
pub struct Keys {
    me: NodeId,
    with: BTreeMap<NodeId, Bytes32>,
}

impl Keys {
    /// `me`'s keys with every other shop of `shops`.
    pub fn new(seed: &str, me: &str, shops: &[NodeId]) -> Keys {
        let with = shops
            .iter()
            .filter(|s| *s != me)
            .map(|s| (s.clone(), pair_key(seed, me, s)))
            .collect();
        Keys {
            me: me.to_string(),
            with,
        }
    }

    pub fn me(&self) -> &str {
        &self.me
    }

    /// The tag for `text` sent to `to`; None if `to` is not a shop we
    /// share a key with.
    pub fn tag(&self, to: &str, text: &str) -> Option<Bytes32> {
        let key = self.with.get(to)?;
        Some(hmac_sha256(key, text.as_bytes()))
    }

    /// [Castro and Liskov, 1999, §5.2]: a message whose tag does not check
    /// is dropped. Works the tag out again and compares every byte.
    pub fn check(&self, from: &str, text: &str, tag: &Bytes32) -> bool {
        match self.tag(from, text) {
            Some(want) => same(&want, tag),
            None => false,
        }
    }
}

/// Every byte compared, whatever the first difference: a comparison that
/// stops early takes longer the more bytes match.
fn same(a: &Bytes32, b: &Bytes32) -> bool {
    a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// A request's or a block's name: SHA-256 of its text.
pub fn digest(text: &str) -> Bytes32 {
    sha256(text.as_bytes())
}

/// Bytes as lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The first 4 bytes as 8 hex digits: how traces print a digest or a tag.
pub fn short(bytes: &[u8]) -> String {
    hex(&bytes[..4.min(bytes.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or(0))
            .collect()
    }

    /// FIPS 180-4's SHA-256 examples (NIST, "Cryptographic Standards
    /// and Guidelines: Examples", SHA256.pdf): one block, two blocks.
    #[test]
    fn sha256_fips_180_4_examples() {
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let two = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(two.len(), 56);
        assert_eq!(
            hex(&sha256(two)),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    /// RFC 4231 §4.2 to §4.8, the HMAC-SHA-256 lines: (case, key, data,
    /// tag). Case 5 keeps only the first 128 bits of the tag (§4.6).
    #[test]
    fn hmac_sha256_rfc_4231_cases() {
        let cases: Vec<(u32, Vec<u8>, Vec<u8>, &str)> = vec![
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
                5,
                vec![0x0c; 20],
                b"Test With Truncation".to_vec(),
                "a3b6167473100ee06e0c796c2955552b",
            ),
            (
                6,
                vec![0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
                    .to_vec(),
                "60e431591ee0b67f0d8a26aacbf5b77f\
                 8e0bc6213728c5140546040f0ee37f54",
            ),
            (
                7,
                vec![0xaa; 131],
                b"This is a test using a larger than block-size key and a \
                  larger than block-size data. The key needs to be hashed \
                  before being used by the HMAC algorithm."
                    .to_vec(),
                "9b09ffa71b942fcb27635fbcd5b0e944\
                 bfdc63644f0713938a7f51535c3a35e2",
            ),
        ];
        for (case, key, data, want) in cases {
            let got = hex(&hmac_sha256(&key, &data));
            assert!(got.starts_with(want), "case {case}: {got}");
        }
    }

    #[test]
    fn a_pair_shares_one_key_and_pairs_differ() {
        let a = pair_key("swaledale", "ruth", "gary");
        assert_eq!(a, pair_key("swaledale", "gary", "ruth"));
        assert_ne!(a, pair_key("swaledale", "alan", "gary"));
        assert_ne!(a, pair_key("heather", "ruth", "gary"));
    }

    #[test]
    fn a_tag_checks_only_for_its_text_and_its_pair() {
        let shops: Vec<NodeId> =
            ["ruth", "gary", "alan"].map(String::from).to_vec();
        let gary = Keys::new("swaledale", "gary", &shops);
        let ruth = Keys::new("swaledale", "ruth", &shops);
        let alan = Keys::new("swaledale", "alan", &shops);
        let tag = gary.tag("ruth", "flour = 12").unwrap_or([0; 32]);
        assert!(ruth.check("gary", "flour = 12", &tag));
        // the count changed after the tag was made
        assert!(!ruth.check("gary", "flour = 14", &tag));
        // Alan shares another key with Gary: Ruth's tag means nothing to him
        assert!(!alan.check("gary", "flour = 12", &tag));
        // nobody shares a key with a shop outside the group
        assert!(gary.tag("tom", "flour = 12").is_none());
    }
}
