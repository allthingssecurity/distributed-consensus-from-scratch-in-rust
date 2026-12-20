//! Chapter 9: market day. Five shops, no book-keeper: any shop takes a
//! customer's request and agrees its place with the others itself.
//!
//!   epaxos      EPaxos* (Ryabinin, Gotsman and Sutra, OPODIS 2025): the
//!               fixed and simpler Egalitarian Paxos. Each command carries
//!               the conflicting commands it must follow (its
//!               dependencies); the shops execute the graph they make.
//!   accord      an Accord-style protocol (Apache Cassandra's CEP-15):
//!               each command carries a hybrid-clock timestamp, and the
//!               shops execute conflicting commands in timestamp order.
//!   scenarios   `quorate sim --scenario market...`
//!   hunt        chapter 8's hunt, for EPaxos* on five shops
//!   net         `quorate epaxos` and `quorate accord` over UDP
//!
//! A command is a customer's `read`, `write` or `cas`. Two commands
//! conflict (interfere) when they touch the same key: their order matters.
//! Commands on different keys commute, and the shops may execute them in
//! any order.

pub mod accord;
pub mod epaxos;
pub mod hunt;
pub mod net;
pub mod scenarios;

use std::collections::BTreeSet;
use std::fmt;

use crate::json::Json;
use crate::node::{Millis, NodeId};
use crate::raft::kv::Kv;
use crate::rng::Stream;

/// The five shops of market day: the four of the book and the
/// wholesaler's depot, a machine (DECISIONS.md).
pub const SHOPS: [&str; 5] = ["ruth", "tom", "alan", "jess", "depot"];

/// Where each shop is on the world lab (`--place`).
pub const PLACES: [(&str, &str); 5] = [
    ("ruth", "london"),
    ("alan", "us-east"),
    ("jess", "us-west"),
    ("tom", "mumbai"),
    ("depot", "sydney"),
];

/// The five shops as names.
pub fn shops() -> Vec<NodeId> {
    SHOPS.map(String::from).to_vec()
}

/// The key a customer's request touches.
pub fn key(req: &Kv) -> Option<i64> {
    match req {
        Kv::Read { key, .. } | Kv::Write { key, .. } | Kv::Cas { key, .. } => {
            Some(*key)
        }
        _ => None,
    }
}

/// Do two requests conflict? Only if they touch the same key.
pub fn conflict(a: &Kv, b: &Kv) -> bool {
    key(a).is_some() && key(a) == key(b)
}

/// A command's name: the shop that took it from the customer and that
/// shop's count, `ruth.3`. Ordered by the count, then the shop.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id {
    pub n: u64,
    pub by: NodeId,
}

impl Id {
    pub fn new(by: &str, n: u64) -> Id {
        Id {
            n,
            by: by.to_string(),
        }
    }

    pub fn parse(s: &str) -> Result<Id, String> {
        let bad = || format!("{s:?} is not a command's name (shop.N)");
        let (by, n) = s.rsplit_once('.').ok_or_else(bad)?;
        let n = n.parse().map_err(|_| bad())?;
        if by.is_empty() {
            return Err(bad());
        }
        Ok(Id::new(by, n))
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}", self.by, self.n)
    }
}

/// A set of commands as `{ruth.1, tom.2}`.
pub fn set(ids: &BTreeSet<Id>) -> String {
    let v: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
    format!("{{{}}}", v.join(", "))
}

pub(crate) fn ids_json(ids: &BTreeSet<Id>) -> Json {
    Json::Arr(ids.iter().map(|i| Json::str(&i.to_string())).collect())
}

pub(crate) fn ids_from(body: &Json, k: &str) -> Result<BTreeSet<Id>, String> {
    let list = body.get(k).and_then(Json::as_arr);
    let list = list.ok_or_else(|| format!("no list {k:?}"))?;
    list.iter()
        .map(|v| {
            v.as_str()
                .ok_or("not a name".to_string())
                .and_then(Id::parse)
        })
        .collect()
}

pub(crate) fn id_from(body: &Json, k: &str) -> Result<Id, String> {
    let s = body.get(k).and_then(Json::as_str);
    Id::parse(s.ok_or_else(|| format!("no name {k:?}"))?)
}

/// Market day's customers: at each shop a write every `every` ms, from
/// `from` to before `until`, the shops a little apart (as chapter 5's
/// `ledger::writes`). A write goes to the shop's own key (1 to 5, in the
/// order of the shops' names) or, `shared` percent of the time, to key 0,
/// which every shop writes: those are the writes that conflict. Which
/// writes go to key 0 comes from the seed's stream "market/SHOP".
pub fn writes(
    all: &[NodeId],
    every: Millis,
    from: Millis,
    until: Millis,
    shared: u64,
    seed: &str,
) -> Vec<(Millis, NodeId, Kv)> {
    let mut names = all.to_vec();
    names.sort();
    let mut out = Vec::new();
    for (k, shop) in names.iter().enumerate() {
        let mut rng = Stream::new(seed, &format!("market/{shop}"));
        let mut at = from + every * k as u64 / names.len().max(1) as u64;
        let mut id = 1;
        while at < until {
            let key = if rng.chance(shared) { 0 } else { k as i64 + 1 };
            out.push((at, shop.clone(), Kv::Write { id, key, value: id }));
            at += every;
            id += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_order() {
        let a = Id::new("ruth", 2);
        assert_eq!(Id::parse("ruth.2"), Ok(a.clone()));
        assert!(Id::parse("ruth").is_err());
        assert!(Id::parse(".3").is_err());
        assert!(Id::new("tom", 1) < a);
        assert!(Id::new("alan", 2) < a);
    }

    #[test]
    fn same_key_conflicts() {
        let w = Kv::Write {
            id: 1,
            key: 0,
            value: 1,
        };
        let r = Kv::Read { id: 2, key: 0 };
        let other = Kv::Read { id: 3, key: 4 };
        assert!(conflict(&w, &r));
        assert!(!conflict(&w, &other));
    }

    #[test]
    fn shared_writes_follow_the_percent() {
        let none = writes(&shops(), 1000, 0, 10_000, 0, "swaledale");
        assert_eq!(none.len(), 50);
        assert!(none.iter().all(|(_, _, w)| key(w) != Some(0)));
        let all = writes(&shops(), 1000, 0, 10_000, 100, "swaledale");
        assert!(all.iter().all(|(_, _, w)| key(w) == Some(0)));
    }
}
