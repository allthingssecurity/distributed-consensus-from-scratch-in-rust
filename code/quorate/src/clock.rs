//! Chapter 2: clocks that don't agree.
//!
//! Four clocks, each a few lines. `TillClock` is a till's own clock as the
//! simulator models it: it gains or loses a set amount every hour, so two
//! tills drift apart. `Lamport` is one counter per node (Lamport, 1978).
//! `VectorClock` is one counter per shop (Fidge, 1988; Mattern, 1988).
//! `Hlc` is the hybrid logical clock, a pair: the largest till time seen
//! and a counter (Kulkarni et al., 2014).

use std::cmp::Ordering;
use std::fmt;

use crate::node::{Millis, NodeId};

/// One hour, in milliseconds.
pub const HOUR: i64 = 3_600_000;

/// A time of day, from milliseconds after midnight: 10:41:08.490.
pub fn clock_time(ms: Millis) -> String {
    let ms = ms % (24 * HOUR as u64);
    let (h, m) = (ms / 3_600_000, ms / 60_000 % 60);
    format!("{h:02}:{m:02}:{:02}.{:03}", ms / 1000 % 60, ms % 1000)
}

/// A till's own clock. It would read `start` at t=0 if it kept perfect
/// time; it gains `gain_per_hour` milliseconds an hour (a negative number
/// loses), counted from `set_at`, the true time it was last set right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TillClock {
    pub start: Millis,
    pub gain_per_hour: i64,
    pub set_at: i64,
}

impl TillClock {
    /// A clock that keeps perfect time and reads `start` at t=0.
    pub fn exact(start: Millis) -> TillClock {
        TillClock {
            start,
            gain_per_hour: 0,
            set_at: 0,
        }
    }

    /// What the till reads at true time `t`: true time, plus what it has
    /// gained since it was set right.
    pub fn reading(&self, t: Millis) -> Millis {
        let since_set = t as i64 - self.set_at;
        // whole milliseconds, rounded towards zero
        let drift = since_set * self.gain_per_hour / HOUR;
        (self.start as i64 + t as i64 + drift).max(0) as Millis
    }
}

/// Lamport's clock: one counter. Lamport (1978): raise it between any two
/// events (IR1); on receiving, set it past the message's stamp (IR2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lamport {
    pub time: u64,
}

impl Lamport {
    /// A send, or anything else the node does: one more.
    pub fn tick(&mut self) -> u64 {
        self.time += 1;
        self.time
    }

    /// A message stamped `stamp` arrives: the larger of the two, plus one.
    pub fn receive(&mut self, stamp: u64) -> u64 {
        self.time = self.time.max(stamp) + 1;
        self.time
    }
}

/// How two vector stamps compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Before,
    After,
    Same,
    /// neither came first: no chain of messages links them
    Neither,
}

/// One counter per shop, in a fixed order of shops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorClock {
    entries: Vec<(NodeId, u64)>,
}

impl VectorClock {
    /// Every shop's entry at 0.
    pub fn new(shops: &[&str]) -> VectorClock {
        let entries = shops.iter().map(|s| (s.to_string(), 0)).collect();
        VectorClock { entries }
    }

    /// One shop's entry (0 for a shop it has never heard of).
    pub fn get(&self, shop: &str) -> u64 {
        self.entries
            .iter()
            .find(|(s, _)| s == shop)
            .map_or(0, |(_, n)| *n)
    }

    fn set(&mut self, shop: &str, n: u64) {
        match self.entries.iter_mut().find(|(s, _)| s == shop) {
            Some(entry) => entry.1 = n,
            None => self.entries.push((shop.to_string(), n)),
        }
    }

    /// An event at `me`: one more in my own entry (Mattern, 1988).
    pub fn tick(&mut self, me: &str) {
        self.set(me, self.get(me) + 1);
    }

    /// A message stamped `other` arrives at `me`: every entry becomes the
    /// larger of the two, then my own entry goes up by one.
    pub fn receive(&mut self, me: &str, other: &VectorClock) {
        for (shop, n) in &other.entries {
            self.set(shop, self.get(shop).max(*n));
        }
        self.tick(me);
    }

    /// Entry by entry: all no larger is "before", all no smaller is
    /// "after", and some larger and some smaller is "neither".
    pub fn compare(&self, other: &VectorClock) -> Order {
        let shops = self.entries.iter().chain(&other.entries);
        let (mut less, mut more) = (false, false);
        for (shop, _) in shops {
            match self.get(shop).cmp(&other.get(shop)) {
                Ordering::Less => less = true,
                Ordering::Greater => more = true,
                Ordering::Equal => {}
            }
        }
        match (less, more) {
            (false, false) => Order::Same,
            (true, false) => Order::Before,
            (false, true) => Order::After,
            (true, true) => Order::Neither,
        }
    }
}

impl fmt::Display for VectorClock {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let parts: Vec<String> = self
            .entries
            .iter()
            .map(|(s, n)| format!("{s} {n}"))
            .collect();
        write!(f, "[{}]", parts.join(", "))
    }
}

/// A hybrid clock's stamp: `l`, the largest till time seen, and `c`, a
/// counter for events that share an `l`. Compared `l` first, then `c`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct HlcStamp {
    pub l: Millis,
    pub c: u64,
}

impl fmt::Display for HlcStamp {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "({}, {})", clock_time(self.l), self.c)
    }
}

/// The hybrid logical clock, with the update rules of Kulkarni et al.
/// (2014): `pt` is the till's own reading at the event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hlc {
    pub now: HlcStamp,
}

impl Hlc {
    /// A send or a local event.
    pub fn tick(&mut self, pt: Millis) -> HlcStamp {
        let old = self.now;
        let l = old.l.max(pt);
        // the till has not passed l: count events at the same l
        let c = if l == old.l { old.c + 1 } else { 0 };
        self.now = HlcStamp { l, c };
        self.now
    }

    /// A message stamped `m` arrives.
    pub fn receive(&mut self, pt: Millis, m: HlcStamp) -> HlcStamp {
        let old = self.now;
        let l = old.l.max(m.l).max(pt);
        let c = if l == old.l && l == m.l {
            old.c.max(m.c) + 1
        } else if l == old.l {
            old.c + 1
        } else if l == m.l {
            m.c + 1
        } else {
            0 // the till's own reading is the largest
        };
        self.now = HlcStamp { l, c };
        self.now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEN_41: Millis = (10 * 3600 + 41 * 60) * 1000;
    const WEEK: i64 = 7 * 24 * HOUR;

    #[test]
    fn clock_time_prints_hours_to_milliseconds() {
        assert_eq!(clock_time(TEN_41 + 8_490), "10:41:08.490");
        assert_eq!(clock_time(0), "00:00:00.000");
        // a day later reads the same time of day
        assert_eq!(clock_time(TEN_41 + 24 * HOUR as u64), "10:41:00.000");
    }

    #[test]
    fn a_till_drifts_by_its_rate() {
        let ruth = TillClock {
            start: TEN_41,
            gain_per_hour: 50,
            set_at: 0,
        };
        let tom = TillClock {
            gain_per_hour: -25,
            ..ruth
        };
        let hour = HOUR as Millis;
        assert_eq!(ruth.reading(hour), TEN_41 + hour + 50);
        assert_eq!(ruth.reading(24 * hour), TEN_41 + 24 * hour + 1_200);
        assert_eq!(tom.reading(24 * hour), TEN_41 + 24 * hour - 600);
        // a week after it was set: 8.4 s fast and 4.2 s slow
        let ruth = TillClock {
            set_at: -WEEK,
            ..ruth
        };
        let tom = TillClock {
            set_at: -WEEK,
            ..tom
        };
        assert_eq!(ruth.reading(90), TEN_41 + 90 + 8_400);
        assert_eq!(tom.reading(120), TEN_41 + 120 - 4_200);
        assert_eq!(TillClock::exact(TEN_41).reading(150), TEN_41 + 150);
    }

    #[test]
    fn lamport_the_larger_plus_one() {
        // chapter 2's by-hand example: alan at 3 sends to tom at 1
        let mut alan = Lamport { time: 2 };
        let mut tom = Lamport { time: 1 };
        let stamp = alan.tick();
        assert_eq!(stamp, 3);
        assert_eq!(tom.receive(stamp), 4);
        // a message stamped lower than the clock still moves it on
        assert_eq!(tom.receive(2), 5);
    }

    #[test]
    fn lamport_ties_broken_by_name_give_one_order() {
        let mut stamps = [(7, "tom"), (7, "alan"), (4, "ruth"), (7, "ruth")];
        stamps.sort();
        assert_eq!(stamps, [(4, "ruth"), (7, "alan"), (7, "ruth"), (7, "tom")]);
    }

    #[test]
    fn vector_clocks_on_the_morning() {
        let shops = ["ruth", "tom", "alan"];
        let mut ruth = VectorClock::new(&shops);
        let mut tom = VectorClock::new(&shops);
        tom.tick("tom"); // message 1 sent
        let m1 = tom.clone();
        ruth.receive("ruth", &m1);
        ruth.tick("ruth"); // message 2 sent
        let m2 = ruth.clone();
        ruth.tick("ruth"); // ruth's sale
        let ruth_sale = ruth.clone();
        tom.receive("tom", &m2);
        tom.tick("tom"); // tom's sale
        assert_eq!(ruth_sale.to_string(), "[ruth 3, tom 1, alan 0]");
        assert_eq!(tom.to_string(), "[ruth 2, tom 3, alan 0]");
        assert_eq!(ruth_sale.compare(&tom), Order::Neither);
        assert_eq!(m2.compare(&tom), Order::Before);
        assert_eq!(tom.compare(&m2), Order::After);
        assert_eq!(m1.compare(&m1.clone()), Order::Same);
    }

    #[test]
    fn a_vector_from_an_unknown_shop_is_taken_in() {
        let mut ruth = VectorClock::new(&["ruth"]);
        let mut jo = VectorClock::new(&["jo"]);
        jo.tick("jo");
        ruth.receive("ruth", &jo);
        assert_eq!(ruth.to_string(), "[ruth 1, jo 1]");
    }

    #[test]
    fn hlc_by_hand() {
        // chapter 2's tiny numbers: ruth's till reads 20 when she sends
        let mut ruth = Hlc::default();
        let m = ruth.tick(20);
        assert_eq!((m.l, m.c), (20, 0));
        // tom's till reads 8 when it arrives, and 9 when he sells
        let mut tom = Hlc {
            now: HlcStamp { l: 7, c: 0 },
        };
        assert_eq!(tom.receive(8, m), HlcStamp { l: 20, c: 1 });
        assert_eq!(tom.tick(9), HlcStamp { l: 20, c: 2 });
        // once tom's till passes 20, the counter starts again
        assert_eq!(tom.tick(21), HlcStamp { l: 21, c: 0 });
    }

    #[test]
    fn hlc_receive_all_three_equal() {
        let mut a = Hlc {
            now: HlcStamp { l: 20, c: 2 },
        };
        let got = a.receive(9, HlcStamp { l: 20, c: 4 });
        assert_eq!(got, HlcStamp { l: 20, c: 5 });
        // the till's own reading is the largest: the counter starts at 0
        assert_eq!(a.receive(30, HlcStamp { l: 25, c: 7 }).c, 0);
    }

    #[test]
    fn hlc_never_goes_back_when_the_till_does() {
        let mut ruth = Hlc::default();
        let before = ruth.tick(8_490);
        // the till is set back 8.4 seconds
        let after = ruth.tick(180);
        assert!(after > before);
        assert_eq!(after, HlcStamp { l: 8_490, c: 1 });
    }
}
