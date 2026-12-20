//! Chapter 10: chained HotStuff's commit rule (Yin, Malkhi, Reiter, Gueta
//! and Abraham, "HotStuff: BFT Consensus in the Lens of Blockchain",
//! PODC 2019; arXiv 1803.05069, §5).
//!
//! Each view has one leader, in turn: view v's is shop (v - 1) mod 4 of
//! (ruth, alan, jess, gary). The leader proposes a block: one stock count
//! (or none), the digest of the block before it, and the view of that
//! block's certificate. Every shop votes for at most one block a view.
//! 2f + 1 votes for a block make a certificate (a QC). Then:
//!
//!   lock    a certified block whose parent is from the view just before
//!           (a two-chain): the shop locks on the parent, and will vote
//!           only for blocks that extend it, unless shown a newer
//!           certificate (the paper's safeNode, its Algorithm 1)
//!   commit  three certified blocks, each the parent of the next, from
//!           three views in a row (a three-chain): the first is committed,
//!           with every block before it
//!
//! A view whose leader proposes nothing ends on a timer, and the next
//! leader builds on the newest certificate it holds.
//!
//! What differs from the paper: there, votes go to the next leader, who
//! joins 2f + 1 signatures into one threshold signature and sends it on;
//! a certificate is one small proof anyone can check. quorate's tags are
//! per pair and prove nothing to a third shop, so every shop sends its vote
//! to every shop and each makes its own certificates: n * n messages a
//! view where HotStuff sends about 2n.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::auth::{Bytes32, Keys, digest, hex, short};
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// A block: view, leader, the parent's digest and view, one count or none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub view: u64,
    pub by: NodeId,
    pub parent: Bytes32,
    pub parent_view: u64,
    pub cmd: String,
}

impl Block {
    pub fn genesis() -> Block {
        Block {
            view: 0,
            by: String::new(),
            parent: [0; 32],
            parent_view: 0,
            cmd: "the empty ledger".into(),
        }
    }

    pub fn text(&self) -> String {
        format!(
            "block|{}|{}|{}|{}|{}",
            self.view,
            self.by,
            hex(&self.parent),
            self.parent_view,
            self.cmd
        )
    }

    pub fn digest(&self) -> Bytes32 {
        digest(&self.text())
    }

    /// "b3": the block of view 3.
    pub fn name(&self) -> String {
        format!("b{}", self.view)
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
    Vote {
        view: u64,
        digest: Bytes32,
        tag: Bytes32,
    },
}

impl Msg {
    pub fn is_vote(&self) -> bool {
        matches!(self, Msg::Vote { .. })
    }

    pub(crate) fn body(&self) -> String {
        match self {
            Msg::Customer { item, count } => format!("{item} = {count}"),
            Msg::Propose { block, .. } => block.text(),
            Msg::Vote { view, digest, .. } => {
                format!("vote|{view}|{}", hex(digest))
            }
        }
    }
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Customer { item, count } => write!(f, "{item} = {count}"),
            Msg::Propose { block, .. } => write!(
                f,
                "propose {}: {}, parent b{} ({})",
                block.name(),
                block.cmd,
                block.parent_view,
                short(&block.parent)
            ),
            Msg::Vote { view, digest, .. } => {
                write!(f, "vote b{view} ({})", short(digest))
            }
        }
    }
}

/// One shop running chained HotStuff.
pub struct HotStuff {
    me: NodeId,
    shops: Vec<NodeId>,
    f: usize,
    keys: Keys,
    /// a view with no certificate ends after this long
    timeout: Millis,
    /// no proposals after this view (a scenario's end)
    last_view: u64,
    /// keep back every proposal (Gary, in the scenario)
    pub silent: bool,
    view: u64,
    voted: u64,
    blocks: BTreeMap<Bytes32, Block>,
    votes: BTreeMap<Bytes32, BTreeSet<NodeId>>,
    certified: BTreeSet<Bytes32>,
    /// the newest certified block, and the block locked on
    high: Bytes32,
    locked: Bytes32,
    committed: Vec<Bytes32>,
    counts: Vec<String>,
}

impl HotStuff {
    pub fn new(
        me: &str,
        shops: &[NodeId],
        keys: Keys,
        timeout: Millis,
        last_view: u64,
    ) -> HotStuff {
        let g = Block::genesis();
        let d = g.digest();
        HotStuff {
            me: me.into(),
            shops: shops.to_vec(),
            f: (shops.len() - 1) / 3,
            keys,
            timeout,
            last_view,
            silent: false,
            view: 0,
            voted: 0,
            blocks: BTreeMap::from([(d, g)]),
            votes: BTreeMap::new(),
            certified: BTreeSet::from([d]),
            high: d,
            locked: d,
            committed: Vec::new(),
            counts: Vec::new(),
        }
    }

    pub fn leader(&self, view: u64) -> &str {
        let n = self.shops.len() as u64;
        &self.shops[((view + n - 1) % n) as usize]
    }

    /// The committed blocks, oldest first.
    pub fn committed(&self) -> Vec<&Block> {
        self.committed
            .iter()
            .filter_map(|d| self.blocks.get(d))
            .collect()
    }

    fn block(&self, d: &Bytes32) -> Option<&Block> {
        self.blocks.get(d)
    }

    fn send_all(
        &self,
        msg: impl Fn(Bytes32) -> Msg,
        out: &mut Vec<Effect<Msg>>,
    ) {
        for s in &self.shops {
            if *s == self.me {
                continue;
            }
            let probe = msg([0; 32]);
            let Some(tag) = self.keys.tag(s, &probe.body()) else {
                continue;
            };
            out.push(Effect::Send {
                to: s.clone(),
                msg: msg(tag),
            });
        }
    }

    fn enter(&mut self, view: u64, out: &mut Vec<Effect<Msg>>) {
        if view <= self.view {
            return;
        }
        self.view = view;
        out.push(Effect::SetTimer {
            id: view,
            after: self.timeout,
        });
        if self.leader(view) != self.me || view > self.last_view {
            return;
        }
        let Some(parent) = self.block(&self.high).cloned() else {
            return;
        };
        let cmd = if self.counts.is_empty() {
            "no count".to_string()
        } else {
            self.counts.remove(0)
        };
        let block = Block {
            view,
            by: self.me.clone(),
            parent: parent.digest(),
            parent_view: parent.view,
            cmd,
        };
        if self.silent {
            out.push(Effect::Note(format!(
                "{} keeps back its proposal for view {view}",
                self.me
            )));
            return;
        }
        let b = block.clone();
        self.send_all(
            |tag| Msg::Propose {
                block: b.clone(),
                tag,
            },
            out,
        );
        self.proposal(&self.me.clone(), block, out);
    }

    /// The paper's safeNode: the block extends the locked one, or its
    /// parent's certificate is newer than the lock.
    fn safe(&self, b: &Block) -> bool {
        let lock_view = self.block(&self.locked).map_or(0, |l| l.view);
        b.parent_view > lock_view || self.extends(b.parent, self.locked)
    }

    fn extends(&self, mut d: Bytes32, ancestor: Bytes32) -> bool {
        loop {
            if d == ancestor {
                return true;
            }
            match self.block(&d) {
                Some(b) if b.view > 0 => d = b.parent,
                _ => return false,
            }
        }
    }

    fn proposal(&mut self, from: &str, b: Block, out: &mut Vec<Effect<Msg>>) {
        if from != self.leader(b.view) || b.by != from {
            out.push(Effect::Note(format!(
                "refused {from}'s proposal: the leader of view {} is {}",
                b.view,
                self.leader(b.view)
            )));
            return;
        }
        // the parent must be certified here: this shop counted its votes
        if !self.certified.contains(&b.parent) {
            out.push(Effect::Note(format!(
                "ignored {}: no certificate here for its parent",
                b.name()
            )));
            return;
        }
        let d = b.digest();
        let name = b.name();
        let view = b.view;
        let safe = self.safe(&b);
        self.blocks.insert(d, b);
        if view < self.view || view <= self.voted || !safe {
            out.push(Effect::Note(format!(
                "does not vote for {name}: already voted in view {}, or it \
                 does not extend the locked block",
                self.voted
            )));
            return;
        }
        self.enter(view, out);
        self.voted = view;
        self.send_all(
            |tag| Msg::Vote {
                view,
                digest: d,
                tag,
            },
            out,
        );
        let me = self.me.clone();
        self.vote(&me, view, d, out);
    }

    fn vote(
        &mut self,
        from: &str,
        view: u64,
        d: Bytes32,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let voters = self.votes.entry(d).or_default();
        voters.insert(from.to_string());
        if voters.len() < 2 * self.f + 1 || self.certified.contains(&d) {
            return;
        }
        let Some(b) = self.block(&d).cloned() else {
            return;
        };
        self.certified.insert(d);
        let n = self.votes.get(&d).map_or(0, BTreeSet::len);
        out.push(Effect::Note(format!(
            "certificate for {}: {n} votes in view {view}",
            b.name()
        )));
        if b.view > self.block(&self.high).map_or(0, |h| h.view) {
            self.high = d;
        }
        self.chain(&b, out);
        self.enter(b.view + 1, out);
    }

    /// The two-chain and three-chain rules, on a block just certified.
    fn chain(&mut self, b2: &Block, out: &mut Vec<Effect<Msg>>) {
        let Some(b1) = self.block(&b2.parent).cloned() else {
            return;
        };
        if b1.view == 0 || b1.view + 1 != b2.view {
            return;
        }
        let lock_view = self.block(&self.locked).map_or(0, |l| l.view);
        if b1.view > lock_view {
            self.locked = b1.digest();
            out.push(Effect::Note(format!(
                "locks on {}: {} and {} are certified, views {} and {}",
                b1.name(),
                b1.name(),
                b2.name(),
                b1.view,
                b2.view
            )));
        }
        let Some(b0) = self.block(&b1.parent).cloned() else {
            return;
        };
        if b0.view == 0 || b0.view + 1 != b1.view {
            return;
        }
        // b0 and every block before it not yet committed, oldest first
        let mut new = Vec::new();
        let mut d = b0.digest();
        while let Some(b) = self.block(&d) {
            if b.view == 0 || self.committed.contains(&d) {
                break;
            }
            new.push(d);
            d = b.parent;
        }
        new.reverse();
        if new.is_empty() {
            return;
        }
        let names: Vec<String> = new
            .iter()
            .filter_map(|d| self.block(d).map(Block::name))
            .collect();
        out.push(Effect::Note(format!(
            "commits {}: {}, {} and {} are certified, views {}, {} and {} \
             in a row",
            names.join(", "),
            b0.name(),
            b1.name(),
            b2.name(),
            b0.view,
            b1.view,
            b2.view
        )));
        self.committed.extend(new);
    }
}

impl Node for HotStuff {
    type Msg = Msg;

    fn handle(&mut self, _now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        match input {
            Input::Start => self.enter(1, &mut out),
            Input::Timer(v) => {
                if v == self.view && v <= self.last_view {
                    out.push(Effect::Note(format!(
                        "view {v}: no certificate after {} ms, on to view {}",
                        self.timeout,
                        v + 1
                    )));
                    self.enter(v + 1, &mut out);
                }
            }
            Input::Message {
                msg: Msg::Customer { item, count },
                ..
            } => self.counts.push(format!("{item} = {count}")),
            Input::Message { from, msg } => {
                let tag = match &msg {
                    Msg::Propose { tag, .. } | Msg::Vote { tag, .. } => *tag,
                    Msg::Customer { .. } => return out,
                };
                if !self.keys.check(&from, &msg.body(), &tag) {
                    out.push(Effect::Note(format!(
                        "refused {from}'s message: its tag does not check"
                    )));
                    return out;
                }
                match msg {
                    Msg::Propose { block, .. } => {
                        self.proposal(&from, block, &mut out)
                    }
                    Msg::Vote { view, digest, .. } => {
                        self.vote(&from, view, digest, &mut out)
                    }
                    Msg::Customer { .. } => {}
                }
            }
        }
        out
    }

    fn status(&self) -> String {
        let c: Vec<String> = self
            .committed()
            .iter()
            .map(|b| format!("{} {}", b.name(), b.cmd))
            .collect();
        let locked = self.block(&self.locked).map_or("b0".into(), Block::name);
        format!(
            "view {}; locked on {locked}; committed: {}",
            self.view,
            if c.is_empty() {
                "nothing".to_string()
            } else {
                c.join(", ")
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bft::pbft::shops;

    fn node(me: &str) -> HotStuff {
        let keys = Keys::new("swaledale", me, &shops());
        HotStuff::new(me, &shops(), keys, 500, 9)
    }

    fn block(view: u64, parent: &Block, cmd: &str, by: &str) -> Block {
        Block {
            view,
            by: by.into(),
            parent: parent.digest(),
            parent_view: parent.view,
            cmd: cmd.into(),
        }
    }

    /// Show `n` a block and 3 votes for it.
    fn certify(n: &mut HotStuff, b: &Block) -> Vec<String> {
        let mut out = Vec::new();
        n.blocks.insert(b.digest(), b.clone());
        for s in ["ruth", "alan", "jess"] {
            n.vote(s, b.view, b.digest(), &mut out);
        }
        out.into_iter()
            .filter_map(|e| match e {
                Effect::Note(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn three_views_in_a_row_commit_the_first() {
        let mut n = node("jess");
        let g = Block::genesis();
        let b1 = block(1, &g, "flour = 12", "ruth");
        let b2 = block(2, &b1, "no count", "alan");
        let b3 = block(3, &b2, "no count", "jess");
        certify(&mut n, &b1);
        let two = certify(&mut n, &b2);
        assert!(two.iter().any(|l| l.starts_with("locks on b1")));
        assert!(n.committed().is_empty());
        let three = certify(&mut n, &b3);
        assert!(three.iter().any(|l| l.starts_with("commits b1:")));
    }

    #[test]
    fn a_gap_in_the_views_delays_the_commit() {
        let mut n = node("jess");
        let g = Block::genesis();
        let b1 = block(1, &g, "a", "ruth");
        let b2 = block(2, &b1, "b", "alan");
        let b3 = block(3, &b2, "c", "jess");
        let b5 = block(5, &b3, "d", "ruth");
        let b6 = block(6, &b5, "e", "alan");
        let b7 = block(7, &b6, "f", "jess");
        for b in [&b1, &b2, &b3, &b5, &b6] {
            certify(&mut n, b);
        }
        let names: Vec<String> =
            n.committed().iter().map(|b| b.name()).collect();
        assert_eq!(names, ["b1"], "b2 waits: views 3 and 5 are not in a row");
        let out = certify(&mut n, &b7);
        assert!(out.iter().any(|l| l.starts_with("commits b2, b3, b5:")));
    }

    #[test]
    fn a_shop_votes_once_a_view_and_never_against_its_lock() {
        let mut n = node("jess");
        let g = Block::genesis();
        let b1 = block(1, &g, "a", "ruth");
        let b2 = block(2, &b1, "b", "alan");
        certify(&mut n, &b1);
        certify(&mut n, &b2); // locked on b1
        // a block of view 3 whose parent is the empty ledger: not safe
        let other = block(3, &g, "x", "jess");
        assert!(!n.safe(&other));
        let fine = block(3, &b2, "c", "jess");
        assert!(n.safe(&fine));
    }
}
