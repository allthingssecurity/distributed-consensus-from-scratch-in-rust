// Copied unchanged from veil 0.12.0 ("TLS from Scratch in Rust", the same author),
// file code/veil/veil/src/sha256.rs, commit 82b8016.
// Licence: MIT. DECISIONS.md lists every edit (none to this file).
//! SHA-256 (FIPS 180-4): any number of bytes in, a 32-byte fingerprint out.
//! The message is padded and cut into 64-byte blocks; each block is folded
//! into a 32-byte state by 64 rounds of mixing on the 32-bit clock, and
//! the state after the last block is the answer.

/// SHA-256's state: eight 32-bit words, 32 bytes.
pub type State = [u32; 8];

/// FIPS 180-4 5.3.3: the starting state. The first 32 bits of the
/// fractional parts of the square roots of 2, 3, 5, 7, 11, 13, 17, 19.
pub const H0: State = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, //
    0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// FIPS 180-4 4.2.2: one constant per round. The first 32 bits of the
/// fractional parts of the cube roots of the first 64 numbers that only
/// 1 and themselves divide (2, 3, 5, 7, 11, ...).
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1,
    0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
    0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// The bytes SHA-256 appends to a message of `len` bytes so that the
/// whole is a multiple of 64 bytes (FIPS 180-4 5.1.1): the byte 0x80
/// (a single 1 bit), zeros, then the length in bits as 8 bytes.
pub fn padding(len: u64) -> Vec<u8> {
    let mut pad = vec![0x80];
    // room for the 8-byte length at the end of the last block
    while (len as usize + pad.len()) % 64 != 56 {
        pad.push(0);
    }
    pad.extend_from_slice(&(len * 8).to_be_bytes());
    pad
}

/// FIPS 180-4 6.2.2 step 1: stretch one block's 16 words into 64, each
/// new word a mix of four earlier ones.
fn schedule(block: &[u8; 64]) -> [u32; 64] {
    let mut w = [0u32; 64];
    for (t, word) in block.as_chunks::<4>().0.iter().enumerate() {
        w[t] = u32::from_be_bytes(*word);
    }
    for t in 16..64 {
        let s0 = w[t - 15].rotate_right(7)
            ^ w[t - 15].rotate_right(18)
            ^ (w[t - 15] >> 3);
        let s1 = w[t - 2].rotate_right(17)
            ^ w[t - 2].rotate_right(19)
            ^ (w[t - 2] >> 10);
        // every + on the 32-bit clock: wrap past 2^32 and keep going
        w[t] = s1
            .wrapping_add(w[t - 7])
            .wrapping_add(s0)
            .wrapping_add(w[t - 16]);
    }
    w
}

/// The compression function (FIPS 180-4 6.2.2): fold one 64-byte block
/// into the state.
pub fn compress(state: &mut State, block: &[u8; 64]) {
    let w = schedule(block);
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for t in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choose = (e & f) ^ (!e & g); // each bit of e picks f or g
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(choose)
            .wrapping_add(K[t])
            .wrapping_add(w[t]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c); // 2 of 3 bits win
        let t2 = s0.wrapping_add(majority);
        // the eight words move down one place; two of them get new values
        (h, g, f, e) = (g, f, e, d.wrapping_add(t1));
        (d, c, b, a) = (c, b, a, t1.wrapping_add(t2));
    }
    // FIPS 180-4 6.2.2 step 4: add the old state back. Each round alone
    // can be undone, step by step; the sum of before and after cannot.
    for (s, x) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *s = s.wrapping_add(x);
    }
}

/// SHA-256 fed a piece at a time: bytes wait in `buf` until a whole
/// 64-byte block is there to compress.
#[derive(Clone)]
pub struct Sha256 {
    state: State,
    buf: Vec<u8>,
    len: u64, // bytes fed so far
}

impl Sha256 {
    pub fn new() -> Self {
        Sha256 {
            state: H0,
            buf: Vec::new(),
            len: 0,
        }
    }

    /// Carry on from a finished fingerprint as if `len` bytes (a whole
    /// number of blocks, padding included) had been fed. The fingerprint
    /// is the state, so nothing stops anyone from doing this.
    pub fn resume(digest: &[u8; 32], len: u64) -> Self {
        let mut state = [0u32; 8];
        for (s, word) in state.iter_mut().zip(digest.as_chunks::<4>().0) {
            *s = u32::from_be_bytes(*word);
        }
        Sha256 {
            state,
            buf: Vec::new(),
            len,
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.len += data.len() as u64;
        self.buf.extend_from_slice(data);
        let whole = self.buf.len() / 64 * 64;
        for block in self.buf[..whole].as_chunks::<64>().0 {
            compress(&mut self.state, block);
        }
        self.buf.drain(..whole);
    }

    pub fn finish(mut self) -> [u8; 32] {
        let pad = padding(self.len);
        self.update(&pad);
        let mut out = [0u8; 32];
        for (bytes, word) in
            out.as_chunks_mut::<4>().0.iter_mut().zip(self.state)
        {
            *bytes = word.to_be_bytes();
        }
        out
    }
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

/// The SHA-256 fingerprint of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn letters_on_a_26_hour_clock() {
        // The toy fingerprint of section 4.2: a = 0 ... z = 25, added on
        // a 26-hour clock. Easy to fool: reorder or trade letters.
        let toy =
            |w: &str| w.bytes().map(|c| (c - b'a') as u32).sum::<u32>() % 26;
        assert_eq!(toy("bat"), 20); // 1 + 0 + 19 = 20, the letter u
        assert_eq!(toy("tab"), 20); // same letters, other order
        assert_eq!(toy("cas"), 20); // b + 1 and t - 1 cancel
        assert_eq!(toy("zzz"), 23); // 75 = 2 * 26 + 23: wraps around
    }

    #[test]
    fn the_32_bit_clock() {
        // 0xffffffff is the last hour; one more wraps to 0
        assert_eq!(0xffff_ffffu32.wrapping_add(1), 0);
        assert_eq!(0xffff_fff0u32.wrapping_add(0x20), 0x10);
        // a rotation moves bits off the right end round to the left
        assert_eq!(0x0000_0001u32.rotate_right(1), 0x8000_0000);
    }

    #[test]
    fn padding_lengths() {
        // "abc": 3 bytes + 0x80 + 52 zeros + 8 length bytes = 64
        let p = padding(3);
        assert_eq!(p.len(), 61);
        assert_eq!(p[0], 0x80);
        assert_eq!(p[53..], [0, 0, 0, 0, 0, 0, 0, 0x18]); // 24 bits
        // 55 bytes still fit one block; 56 need a second
        assert_eq!(55 + padding(55).len(), 64);
        assert_eq!(56 + padding(56).len(), 128);
    }

    #[test]
    fn fips_vectors() {
        // FIPS 180-2, Appendix B.1, B.2 and B.3
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex(&sha256(&vec![b'a'; 1_000_000])),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn pieces_give_the_same_answer() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
        let mut h = Sha256::new();
        for piece in data.chunks(37) {
            h.update(piece);
        }
        assert_eq!(h.finish(), sha256(&data));
    }
}
