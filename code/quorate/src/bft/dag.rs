//! Chapter 10: a round-based DAG of blocks, in the Narwhal and Bullshark
//! line (Danezis et al., EuroSys 2022, §3.1; Spiegelman et al., CCS 2022,
//! and its partially synchronous write-up, arXiv 2209.05633, §2.2).
//!
//! Every shop proposes one block a round. A block of round r names (by
//! digest) at least 2f + 1 blocks of round r - 1: its parents. No block is
//! a proposal to vote on; the blocks themselves are the votes.
//!
//!   spread   a block reaches every shop by Bracha's reliable broadcast
//!            (Bracha, Information and Computation, 1987): each shop
//!            echoes the first block it gets from an author for a round,
//!            and only that one; on 2f + 1 matching echoes (or f + 1
//!            readies) it says ready; on 2f + 1 readies it takes the block.
//!            Then every correct shop ends with the same block from each
//!            author for each round, or none
//!   anchor   each even round has a leader, in turn from ruth; its block
//!            there is the anchor
//!   commit   an anchor with at least f + 1 votes, blocks of the next round
//!            that name it as a parent, is committed; so is every earlier
//!            anchor it reaches by parent links; each committed anchor's
//!            history (the blocks it reaches, not yet ordered) goes into
//!            the order, sorted by round and then author
//!
//! A shop moves to the next round once it holds 2f + 1 blocks of its
//! round, and, in an even round, the anchor too or 400 ms have passed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::auth::{Bytes32, Keys, digest, hex, short};
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// How long a shop waits for an even round's anchor.
pub const ANCHOR_WAIT: Millis = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub round: u64,
    pub by: NodeId,
    /// the parents' digests, in order
    pub parents: Vec<Bytes32>,
    pub cmd: String,
}

impl Block {
    pub fn text(&self) -> String {
        let p: Vec<String> = self.parents.iter().map(|d| hex(d)).collect();
        format!(
            "dag|{}|{}|{}|{}",
            self.round,
            self.by,
            p.join(","),
            self.cmd
        )
    }

    pub fn digest(&self) -> Bytes32 {
        digest(&self.text())
    }

    /// "ruth/2": Ruth's block of round 2.
    pub fn name(&self) -> String {
        format!("{}/{}", self.by, self.round)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Customer {
        item: String,
        count: i64,
    },
    Propose {
        block: Block,
        tag: Bytes32,
    },
    Echo {
        block: Block,
        tag: Bytes32,
    },
    Ready {
        round: u64,
        by: NodeId,
        digest: Bytes32,
        tag: Bytes32,
    },
}

impl Msg {
    pub fn is_customer(&self) -> bool {
        matches!(self, Msg::Customer { .. })
    }

    pub(crate) fn body(&self) -> String {
        match self {
            Msg::Customer { item, count } => format!("{item} = {count}"),
            Msg::Propose { block, .. } => format!("propose|{}", block.text()),
            Msg::Echo { block, .. } => format!("echo|{}", block.text()),
            Msg::Ready {
                round, by, digest, ..
            } => format!("ready|{round}|{by}|{}", hex(digest)),
        }
    }

    fn tag(&self) -> Option<Bytes32> {
        match self {
            Msg::Customer { .. } => None,
            Msg::Propose { tag, .. }
            | Msg::Echo { tag, .. }
            | Msg::Ready { tag, .. } => Some(*tag),
        }
    }

    /// The same message with another tag.
    pub fn with_tag(&self, t: Bytes32) -> Msg {
        let mut m = self.clone();
        match &mut m {
            Msg::Customer { .. } => {}
            Msg::Propose { tag, .. }
            | Msg::Echo { tag, .. }
            | Msg::Ready { tag, .. } => *tag = t,
        }
        m
    }
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Customer { item, count } => write!(f, "{item} = {count}"),
            Msg::Propose { block, .. } => {
                write!(f, "block {}: {}", block.name(), block.cmd)
            }
            Msg::Echo { block, .. } => write!(f, "echo {}", block.name()),
            Msg::Ready {
                round, by, digest, ..
            } => write!(f, "ready {by}/{round} ({})", short(digest)),
        }
    }
}

type Key = (u64, NodeId);

/// One shop building the DAG.
pub struct Dag {
    me: NodeId,
    shops: Vec<NodeId>,
    f: usize,
    keys: Keys,
    last_round: u64,
    round: u64,
    /// when this shop entered its round
    since: Millis,
    now: Millis,
    echoed: BTreeMap<Key, Bytes32>,
    echoes: BTreeMap<Bytes32, BTreeSet<NodeId>>,
    readies: BTreeMap<Bytes32, BTreeSet<NodeId>>,
    ready_sent: BTreeSet<Key>,
    bytes: BTreeMap<Bytes32, Block>,
    /// taken by the broadcast, waiting for parents
    taken: BTreeSet<Bytes32>,
    /// the DAG: round -> author -> digest
    dag: BTreeMap<u64, BTreeMap<NodeId, Bytes32>>,
    in_dag: BTreeSet<Bytes32>,
    last_anchor: u64,
    order: Vec<Bytes32>,
    ordered: BTreeSet<Bytes32>,
    counts: Vec<String>,
}

impl Dag {
    pub fn new(me: &str, shops: &[NodeId], keys: Keys, last_round: u64) -> Dag {
        Dag {
            me: me.into(),
            shops: shops.to_vec(),
            f: (shops.len() - 1) / 3,
            keys,
            last_round,
            round: 0,
            since: 0,
            now: 0,
            echoed: BTreeMap::new(),
            echoes: BTreeMap::new(),
            readies: BTreeMap::new(),
            ready_sent: BTreeSet::new(),
            bytes: BTreeMap::new(),
            taken: BTreeSet::new(),
            dag: BTreeMap::new(),
            in_dag: BTreeSet::new(),
            last_anchor: 0,
            order: Vec::new(),
            ordered: BTreeSet::new(),
            counts: Vec::new(),
        }
    }

    /// The leader of even round r: ruth for 2, alan for 4, and so on.
    pub fn leader(&self, r: u64) -> &str {
        let n = self.shops.len() as u64;
        &self.shops[((r / 2 + n - 1) % n) as usize]
    }

    /// The blocks in the order this shop committed them.
    pub fn order(&self) -> Vec<&Block> {
        self.order
            .iter()
            .filter_map(|d| self.bytes.get(d))
            .collect()
    }

    fn to_all(&self, m: &Msg, out: &mut Vec<Effect<Msg>>) {
        for s in &self.shops {
            if *s == self.me {
                continue;
            }
            if let Some(t) = self.keys.tag(s, &m.body()) {
                out.push(Effect::Send {
                    to: s.clone(),
                    msg: m.with_tag(t),
                });
            }
        }
    }

    fn propose(&mut self, out: &mut Vec<Effect<Msg>>) {
        let r = self.round + 1;
        if r > self.last_round {
            return;
        }
        let parents: Vec<Bytes32> = self
            .dag
            .get(&self.round)
            .map(|m| m.values().copied().collect())
            .unwrap_or_default();
        let names: Vec<String> = parents
            .iter()
            .filter_map(|d| self.bytes.get(d).map(|b| b.by.clone()))
            .collect();
        let cmd = if self.counts.is_empty() {
            "no count".into()
        } else {
            self.counts.remove(0)
        };
        let block = Block {
            round: r,
            by: self.me.clone(),
            parents,
            cmd,
        };
        self.round = r;
        self.since = self.now;
        let what = if r == 1 {
            "no parents".to_string()
        } else {
            format!("parents: {} of round {}", names.join(" "), r - 1)
        };
        out.push(Effect::Note(format!(
            "proposes {}: {}; {what}",
            block.name(),
            block.cmd
        )));
        if r.is_multiple_of(2) {
            out.push(Effect::SetTimer {
                id: r,
                after: ANCHOR_WAIT,
            });
        }
        let m = Msg::Propose {
            block: block.clone(),
            tag: [0; 32],
        };
        self.to_all(&m, out);
        let me = self.me.clone();
        self.proposed(&me, block, out);
    }

    /// A block from its author: echo it, if it is the first of the round.
    fn proposed(&mut self, from: &str, b: Block, out: &mut Vec<Effect<Msg>>) {
        if b.by != from {
            return;
        }
        let d = b.digest();
        let key = (b.round, b.by.clone());
        if let Some(had) = self.echoed.get(&key) {
            if *had != d {
                out.push(Effect::Note(format!(
                    "refused {from}'s second block for round {}: it echoed \
                     {} ({}) already, not this one ({})",
                    b.round,
                    b.name(),
                    short(had),
                    short(&d)
                )));
            }
            return;
        }
        self.echoed.insert(key, d);
        let m = Msg::Echo {
            block: b.clone(),
            tag: [0; 32],
        };
        self.to_all(&m, out);
        let me = self.me.clone();
        self.echo(&me, b, out);
    }

    fn echo(&mut self, from: &str, b: Block, out: &mut Vec<Effect<Msg>>) {
        let d = b.digest();
        let key = (b.round, b.by.clone());
        self.bytes.entry(d).or_insert(b);
        let n = {
            let e = self.echoes.entry(d).or_default();
            e.insert(from.to_string());
            e.len()
        };
        if n > 2 * self.f {
            self.ready(key, d, out);
        }
        self.try_take(d, out);
    }

    fn ready(&mut self, key: Key, d: Bytes32, out: &mut Vec<Effect<Msg>>) {
        if !self.ready_sent.insert(key.clone()) {
            return;
        }
        let m = Msg::Ready {
            round: key.0,
            by: key.1,
            digest: d,
            tag: [0; 32],
        };
        self.to_all(&m, out);
        let me = self.me.clone();
        self.got_ready(&me, d, out);
    }

    fn got_ready(
        &mut self,
        from: &str,
        d: Bytes32,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let n = {
            let r = self.readies.entry(d).or_default();
            r.insert(from.to_string());
            r.len()
        };
        if n > self.f
            && let Some(b) = self.bytes.get(&d)
        {
            let key = (b.round, b.by.clone());
            self.ready(key, d, out);
        }
        self.try_take(d, out);
    }

    fn try_take(&mut self, d: Bytes32, out: &mut Vec<Effect<Msg>>) {
        let enough = self.readies.get(&d).is_some_and(|r| r.len() > 2 * self.f);
        if !enough || self.in_dag.contains(&d) || !self.bytes.contains_key(&d) {
            return;
        }
        self.taken.insert(d);
        // add every taken block whose parents are all in, until none is
        loop {
            let ready: Vec<Bytes32> = self
                .taken
                .iter()
                .filter(|d| {
                    self.bytes.get(*d).is_some_and(|b| {
                        b.parents.iter().all(|p| self.in_dag.contains(p))
                    })
                })
                .copied()
                .collect();
            if ready.is_empty() {
                break;
            }
            for d in ready {
                self.taken.remove(&d);
                self.in_dag.insert(d);
                if let Some(b) = self.bytes.get(&d) {
                    self.dag
                        .entry(b.round)
                        .or_default()
                        .insert(b.by.clone(), d);
                }
            }
        }
        self.commit(out);
        self.advance(false, out);
    }

    fn anchor(&self, r: u64) -> Option<Bytes32> {
        self.dag.get(&r)?.get(self.leader(r)).copied()
    }

    fn advance(&mut self, timed_out: bool, out: &mut Vec<Effect<Msg>>) {
        let r = self.round;
        let have = self.dag.get(&r).map_or(0, BTreeMap::len);
        if r == 0 || have < 2 * self.f + 1 {
            return;
        }
        if r.is_multiple_of(2) && self.anchor(r).is_none() && !timed_out {
            return;
        }
        self.propose(out);
    }

    /// Does `from` reach `to` by parent links?
    fn reaches(&self, from: Bytes32, to: Bytes32) -> bool {
        let mut seen = BTreeSet::new();
        let mut todo = vec![from];
        while let Some(d) = todo.pop() {
            if d == to {
                return true;
            }
            if !seen.insert(d) {
                continue;
            }
            if let Some(b) = self.bytes.get(&d) {
                todo.extend(b.parents.iter().copied());
            }
        }
        false
    }

    fn commit(&mut self, out: &mut Vec<Effect<Msg>>) {
        let mut r = self.last_anchor + 2;
        while self.dag.contains_key(&(r + 1)) {
            let Some(a) = self.anchor(r) else {
                r += 2;
                continue;
            };
            let votes = self.dag.get(&(r + 1)).map_or(0, |m| {
                m.values()
                    .filter(|d| {
                        self.bytes
                            .get(*d)
                            .is_some_and(|b| b.parents.contains(&a))
                    })
                    .count()
            });
            if votes <= self.f {
                r += 2;
                continue;
            }
            // earlier anchors this one reaches, newest first
            let mut chain = vec![(r, a)];
            let mut cur = a;
            let mut back = r;
            while back > self.last_anchor + 2 {
                back -= 2;
                if let Some(e) = self.anchor(back)
                    && self.reaches(cur, e)
                {
                    chain.push((back, e));
                    cur = e;
                }
            }
            chain.reverse();
            for (ar, ad) in chain {
                self.order_history(ar, ad, votes, r, out);
            }
            self.last_anchor = r;
            r += 2;
        }
    }

    fn order_history(
        &mut self,
        ar: u64,
        ad: Bytes32,
        votes: usize,
        direct: u64,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let mut todo = vec![ad];
        let mut hist: BTreeSet<(u64, NodeId, Bytes32)> = BTreeSet::new();
        while let Some(d) = todo.pop() {
            if self.ordered.contains(&d) {
                continue;
            }
            let Some(b) = self.bytes.get(&d) else {
                continue;
            };
            if hist.insert((b.round, b.by.clone(), d)) {
                todo.extend(b.parents.iter().copied());
            }
        }
        let names: Vec<String> =
            hist.iter().map(|(r, by, _)| format!("{by}/{r}")).collect();
        let why = if ar == direct {
            format!("{votes} votes in round {}", ar + 1)
        } else {
            format!("reached from the anchor of round {direct}")
        };
        let leader = self.leader(ar).to_string();
        out.push(Effect::Note(format!(
            "commits anchor {leader}/{ar} ({why}): orders {}",
            names.join(" ")
        )));
        for (_, _, d) in hist {
            self.ordered.insert(d);
            self.order.push(d);
        }
    }
}

impl Node for Dag {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        self.now = now;
        let mut out = Vec::new();
        match input {
            Input::Start => self.propose(&mut out),
            Input::Timer(r) => {
                if r == self.round {
                    self.advance(true, &mut out);
                }
            }
            Input::Message {
                msg: Msg::Customer { item, count },
                ..
            } => self.counts.push(format!("{item} = {count}")),
            Input::Message { from, msg } => {
                let Some(tag) = msg.tag() else { return out };
                if !self.keys.check(&from, &msg.body(), &tag) {
                    out.push(Effect::Note(format!(
                        "refused {from}'s message: its tag does not check"
                    )));
                    return out;
                }
                match msg {
                    Msg::Propose { block, .. } => {
                        self.proposed(&from, block, &mut out)
                    }
                    Msg::Echo { block, .. } => {
                        self.echo(&from, block, &mut out)
                    }
                    Msg::Ready { digest, .. } => {
                        self.got_ready(&from, digest, &mut out)
                    }
                    Msg::Customer { .. } => {}
                }
            }
        }
        out
    }

    fn status(&self) -> String {
        let names: Vec<String> = self
            .order()
            .iter()
            .map(|b| format!("{} {}", b.name(), b.cmd))
            .collect();
        format!("round {}; order: {}", self.round, names.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bft::pbft::shops;

    fn node(me: &str) -> Dag {
        Dag::new(me, &shops(), Keys::new("swaledale", me, &shops()), 9)
    }

    #[test]
    fn anchors_take_turns_from_ruth() {
        let n = node("jess");
        assert_eq!(n.leader(2), "ruth");
        assert_eq!(n.leader(4), "alan");
        assert_eq!(n.leader(6), "jess");
        assert_eq!(n.leader(8), "gary");
        assert_eq!(n.leader(10), "ruth");
    }

    #[test]
    fn a_second_block_for_a_round_is_not_echoed() {
        let mut n = node("jess");
        let mut out = Vec::new();
        let a = Block {
            round: 1,
            by: "gary".into(),
            parents: vec![],
            cmd: "flour = 40".into(),
        };
        let mut b = a.clone();
        b.cmd = "flour = 44".into();
        n.proposed("gary", a, &mut out);
        let sent = out.len();
        n.proposed("gary", b, &mut out);
        assert_eq!(out.len(), sent + 1, "a note, no echo");
        assert!(
            matches!(&out[sent], Effect::Note(s) if s.contains("second block"))
        );
    }
}
