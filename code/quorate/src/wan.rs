//! Chapter 4: delays between real places, for the simulator.
//!
//! The world lab measured the round trip between its machines
//! (`code/lab/world-rtt.tsv`: London to Mumbai 395 ms and back). This table
//! gives each pair of shops a one-way delay of half that round trip, plus
//! a little spread, so a run on the Mac takes as long between "London" and
//! "Mumbai" as the real machines did. The file is read by the program's
//! command line, never by a node; a test embeds it with `include_str!`.

use std::collections::BTreeMap;

use crate::node::{Millis, NodeId};

/// One-way delays between places, from a measured round-trip table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wan {
    /// node -> place: ("tom", "mumbai")
    pub place: BTreeMap<NodeId, String>,
    /// (place, place) in both orders -> median round trip, ms
    pub rtt: BTreeMap<(String, String), Millis>,
    /// extra spread on top of half the round trip, percent
    pub jitter: u64,
}

impl Wan {
    /// Read world-rtt.tsv: `#` lines and the `a b rtt_ms` header are
    /// skipped; each round trip is rounded to whole milliseconds (96.5
    /// becomes 97). `place` names each shop's place: ("tom", "mumbai").
    pub fn parse(
        tsv: &str,
        place: &[(&str, &str)],
        jitter: u64,
    ) -> Result<Wan, String> {
        let mut rtt = BTreeMap::new();
        for line in tsv.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split_whitespace().collect();
            let [a, b, ms] = cols[..] else {
                return Err(format!("{line:?}: not \"a b rtt_ms\""));
            };
            if ms == "rtt_ms" {
                continue;
            }
            let ms: f64 = ms
                .parse()
                .map_err(|_| format!("{line:?}: {ms:?} is not milliseconds"))?;
            if !(0.0..=60_000.0).contains(&ms) {
                return Err(format!("{line:?}: {ms} ms is out of range"));
            }
            let ms = ms.round() as Millis;
            rtt.insert((a.to_string(), b.to_string()), ms);
            rtt.insert((b.to_string(), a.to_string()), ms);
        }
        let mut places = BTreeMap::new();
        for (node, at) in place {
            let known = rtt.keys().any(|(a, _)| a == at);
            if !known {
                return Err(format!("no place {at:?} in the table"));
            }
            places.insert(node.to_string(), at.to_string());
        }
        Ok(Wan {
            place: places,
            rtt,
            jitter,
        })
    }

    /// `ruth=london,alan=us-east,tom=mumbai` as pairs.
    pub fn places(text: &str) -> Result<Vec<(String, String)>, String> {
        text.split(',')
            .filter(|p| !p.is_empty())
            .map(|p| match p.split_once('=') {
                Some((n, at)) if !n.is_empty() && !at.is_empty() => {
                    Ok((n.to_string(), at.to_string()))
                }
                _ => Err(format!("{p:?} is not shop=place")),
            })
            .collect()
    }

    /// (lo, hi) for a copy from `from` to `to`: lo = rtt / 2,
    /// hi = lo + lo * jitter / 100; None when either node has no place,
    /// so the simulator's own delay range applies.
    pub fn delay(&self, from: &str, to: &str) -> Option<(Millis, Millis)> {
        let a = self.place.get(from)?;
        let b = self.place.get(to)?;
        let rtt = self.rtt.get(&(a.clone(), b.clone()))?;
        let lo = rtt / 2;
        Some((lo, lo + lo * self.jitter / 100))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = include_str!("../../lab/world-rtt.tsv");

    fn trio() -> Wan {
        let at = [("ruth", "london"), ("alan", "us-east"), ("tom", "mumbai")];
        Wan::parse(TABLE, &at, 10).unwrap()
    }

    #[test]
    fn half_the_round_trip_each_way() {
        let wan = trio();
        // london-mumbai 395 ms: 197 ms one way, plus up to 10%
        assert_eq!(wan.delay("ruth", "tom"), Some((197, 216)));
        assert_eq!(wan.delay("tom", "ruth"), Some((197, 216)));
        // 96.5 rounds to 97, and 97 / 2 is 48 whole ms
        assert_eq!(wan.delay("ruth", "alan"), Some((48, 52)));
        assert_eq!(wan.delay("alan", "tom"), Some((156, 171)));
        assert_eq!(wan.delay("ruth", "jess"), None);
    }

    #[test]
    fn bad_tables_and_places_are_refused() {
        assert!(Wan::parse("a b", &[], 0).is_err());
        assert!(Wan::parse("a b slow", &[], 0).is_err());
        assert!(Wan::parse(TABLE, &[("ruth", "leeds")], 0).is_err());
        assert!(Wan::places("ruth=london,tom").is_err());
        let p = Wan::places("ruth=london,tom=mumbai").unwrap();
        assert_eq!(p[1], ("tom".to_string(), "mumbai".to_string()));
    }
}
