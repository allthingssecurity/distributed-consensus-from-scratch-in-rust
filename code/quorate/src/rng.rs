//! The simulator's random source, made from a seed word.
//!
//! Every random choice the simulator makes (lose this message? copy it?
//! how long does it take?) is drawn from a `Stream`. A stream starts from
//! the seed word and a label naming the kind of choice, so the same seed
//! gives the same choices on every machine, and the choices of one kind
//! never move when another kind draws more or fewer numbers.

/// FNV-1a: turns a word into a 64-bit number, the same on every machine.
fn fnv1a(word: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in word.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// One labelled stream of random numbers (the SplitMix64 generator).
#[derive(Clone, Debug)]
pub struct Stream {
    state: u64,
}

impl Stream {
    /// The stream for `label` ("lose", "delay", ...) under `seed`.
    pub fn new(seed: &str, label: &str) -> Stream {
        Stream {
            state: fnv1a(&format!("{seed}/{label}")),
        }
    }

    /// The next number, from 0 to 2^64 - 1.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 to n - 1 (n must be at least 1). The remainder
    /// favours small numbers by less than one part in 10^15 for the
    /// small n the simulator uses.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }

    /// A number from lo to hi, both included.
    pub fn between(&mut self, lo: u64, hi: u64) -> u64 {
        if hi <= lo {
            self.next_u64();
            return lo;
        }
        lo + self.below(hi - lo + 1)
    }

    /// true `percent` times in 100.
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_numbers() {
        let mut a = Stream::new("swaledale", "delay");
        let mut b = Stream::new("swaledale", "delay");
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn labels_and_seeds_give_other_numbers() {
        let first = |s: &str, l: &str| Stream::new(s, l).next_u64();
        assert_ne!(first("swaledale", "lose"), first("swaledale", "delay"));
        assert_ne!(first("swaledale", "lose"), first("heather", "lose"));
    }

    #[test]
    fn between_stays_in_range() {
        let mut s = Stream::new("swaledale", "delay");
        for _ in 0..1000 {
            let d = s.between(20, 300);
            assert!((20..=300).contains(&d));
        }
        assert_eq!(s.between(60, 60), 60);
    }

    #[test]
    fn fnv_of_a_known_word() {
        // FNV-1a's published value for the empty string, and for "a"
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
    }
}
