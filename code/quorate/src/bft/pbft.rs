//! Chapter 10: PBFT's normal case on four shops (Castro and Liskov,
//! "Practical Byzantine Fault Tolerance", OSDI 1999, §4.2).
//!
//! The shops take turns as the primary, one view each: the primary of view
//! v is shop number v mod 4 in the book's order (ruth, alan, jess, gary).
//! A customer's request goes to the primary, which gives it a slot (a
//! ledger line) and sends a pre-prepare. Then two rounds:
//!
//!   prepare  each backup that accepts the pre-prepare tells every shop;
//!            a shop is prepared when it holds the pre-prepare and 2f
//!            matching prepares from different backups
//!   commit   each prepared shop tells every shop; a shop writes the line
//!            once it is prepared and holds 2f + 1 matching commits
//!
//! Every message carries an HMAC tag for its receiver (`auth.rs`, the
//! paper's §5.2). What is not built: the view change (§4.4), checkpoints
//! and garbage collection (§4.3), and signed customer requests (§4.1). In
//! place of the paper's state transfer, a shop that did not prepare a
//! slot writes it once it holds 2f + 1 matching commits that carry the
//! request: at least f + 1 of them come from correct shops, each prepared,
//! which is the paper's committed(m, v, n).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::auth::{Bytes32, Keys, digest, hex, short};
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// The four shops of chapter 10, in the order that numbers them: the
/// primary of view v is `SHOPS[v % 4]`.
pub const SHOPS: [&str; 4] = ["ruth", "alan", "jess", "gary"];

/// How often a shop sends again what a slot still waits for.
pub const RESEND: Millis = 300;

/// The slots a primary may hand out ahead (the paper's water marks, with
/// the low one at 0: no checkpoints here).
pub const WINDOW: u64 = 1_000;

/// A customer's request: the shop that took it, its count there, and the
/// stock count the customer gave.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Req {
    pub by: NodeId,
    pub n: u64,
    pub item: String,
    pub count: i64,
}

impl fmt::Display for Req {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{} {} = {}", self.by, self.n, self.item, self.count)
    }
}

impl Req {
    /// SHA-256 of the request's text: the name the shops vote on.
    pub fn digest(&self) -> Bytes32 {
        digest(&self.to_string())
    }
}

/// What travels between shops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// a request handed on to the primary
    Request(Req),
    /// the primary's proposal: this request goes in this slot
    PrePrepare {
        view: u64,
        seq: u64,
        digest: Bytes32,
        req: Req,
    },
    /// "I hold the primary's pre-prepare for this slot"
    Prepare {
        view: u64,
        seq: u64,
        digest: Bytes32,
    },
    /// "I am prepared"; carries the request, for a shop that missed it
    Commit {
        view: u64,
        seq: u64,
        digest: Bytes32,
        req: Req,
    },
    /// "what was written in this slot?"
    Ask { view: u64, seq: u64 },
}

impl Body {
    /// The exact text the tag covers: every field, digests in full.
    pub fn text(&self) -> String {
        match self {
            Body::Request(r) => format!("request|{r}"),
            Body::PrePrepare {
                view,
                seq,
                digest,
                req,
            } => format!("pre-prepare|{view}|{seq}|{}|{req}", hex(digest)),
            Body::Prepare { view, seq, digest } => {
                format!("prepare|{view}|{seq}|{}", hex(digest))
            }
            Body::Commit {
                view,
                seq,
                digest,
                req,
            } => format!("commit|{view}|{seq}|{}|{req}", hex(digest)),
            Body::Ask { view, seq } => format!("ask|{view}|{seq}"),
        }
    }

    pub fn slot(&self) -> Option<(u64, u64)> {
        match self {
            Body::Request(_) => None,
            Body::PrePrepare { view, seq, .. }
            | Body::Prepare { view, seq, .. }
            | Body::Commit { view, seq, .. }
            | Body::Ask { view, seq } => Some((*view, *seq)),
        }
    }
}

impl fmt::Display for Body {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Body::Request(r) => write!(f, "request {r}"),
            Body::PrePrepare {
                view,
                seq,
                digest,
                req,
            } => write!(
                f,
                "pre-prepare view {view}, slot {seq}: {req}, digest {}",
                short(digest)
            ),
            Body::Prepare { view, seq, digest } => write!(
                f,
                "prepare view {view}, slot {seq}, digest {}",
                short(digest)
            ),
            Body::Commit {
                view,
                seq,
                digest,
                req,
            } => write!(
                f,
                "commit view {view}, slot {seq}: {req}, digest {}",
                short(digest)
            ),
            Body::Ask { view, seq } => write!(f, "ask view {view}, slot {seq}"),
        }
    }
}

/// A message: from a customer at the counter, to a customer, or between
/// shops with its tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// a customer gives a stock count
    Customer { item: String, count: i64 },
    /// the shop tells its customer the count is in the ledger
    Written { req: Req, line: u64 },
    /// between shops: the body and the tag for its receiver
    Net { body: Body, tag: Bytes32 },
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Customer { item, count } => write!(f, "{item} = {count}"),
            Msg::Written { req, line } => {
                write!(f, "written: {req}, on line {line}")
            }
            Msg::Net { body, tag } => write!(f, "{body}, tag {}", short(tag)),
        }
    }
}

impl Msg {
    /// For a trace that leaves out the shops' questions.
    pub fn is_ask(&self) -> bool {
        matches!(
            self,
            Msg::Net {
                body: Body::Ask { .. },
                ..
            }
        )
    }
}

/// What one shop holds for one slot of the current view.
#[derive(Clone, Debug, Default)]
pub struct Slot {
    /// the pre-prepare this shop accepted: its digest and request
    pub pre: Option<(Bytes32, Req)>,
    /// each backup's prepare: the digest it backed
    pub prepares: BTreeMap<NodeId, Bytes32>,
    /// each shop's commit
    pub commits: BTreeMap<NodeId, (Bytes32, Req)>,
    /// this shop's own messages for the slot, sent again until written
    pub mine: Vec<Body>,
    pub prepared: bool,
    /// when this shop first heard of the slot
    pub opened: Millis,
}

/// One shop running PBFT.
pub struct Pbft {
    me: NodeId,
    shops: Vec<NodeId>,
    f: usize,
    keys: Keys,
    view: u64,
    /// requests this shop's customers made, by their count
    took: u64,
    /// this shop's requests not yet written
    waiting: BTreeMap<u64, (Req, Millis)>,
    /// as primary: the last slot handed out, and each request's slot
    next_seq: u64,
    assigned: BTreeMap<(NodeId, u64), u64>,
    slots: BTreeMap<u64, Slot>,
    /// the ledger: line -> request, written once, never changed
    ledger: BTreeMap<u64, Req>,
    /// the highest slot this shop has heard of
    heard: u64,
    /// the time of the input being handled
    now: Millis,
    /// how many messages each check refused
    pub refused: BTreeMap<&'static str, u64>,
}

impl Pbft {
    /// A shop of `shops` (in the book's order), in view `view`. PBFT needs
    /// n = 3f + 1 shops to survive f that lie (the paper's §3); with
    /// fewer, the shops are not built.
    pub fn new(
        me: &str,
        shops: &[NodeId],
        f: usize,
        keys: Keys,
        view: u64,
    ) -> Result<Pbft, String> {
        let n = shops.len();
        if n < 3 * f + 1 {
            return Err(format!(
                "{n} shops cannot survive {f} that lie: PBFT needs \
                 3f + 1 = {}",
                3 * f + 1
            ));
        }
        if !shops.iter().any(|s| s == me) {
            return Err(format!("{me} is not one of the shops"));
        }
        Ok(Pbft {
            me: me.to_string(),
            shops: shops.to_vec(),
            f,
            keys,
            view,
            took: 0,
            waiting: BTreeMap::new(),
            next_seq: 0,
            assigned: BTreeMap::new(),
            slots: BTreeMap::new(),
            ledger: BTreeMap::new(),
            heard: 0,
            now: 0,
            refused: BTreeMap::new(),
        })
    }

    pub fn me(&self) -> &str {
        &self.me
    }

    pub fn ledger(&self) -> &BTreeMap<u64, Req> {
        &self.ledger
    }

    pub fn view(&self) -> u64 {
        self.view
    }

    /// The requests this shop's customers made that are not written yet.
    pub fn waiting(&self) -> impl Iterator<Item = &Req> {
        self.waiting.values().map(|(r, _)| r)
    }

    /// What this shop holds for slot `seq`.
    pub fn slot(&self, seq: u64) -> Option<&Slot> {
        self.slots.get(&seq)
    }

    /// The slots this shop holds anything for.
    pub fn slots(&self) -> impl Iterator<Item = (&u64, &Slot)> {
        self.slots.iter()
    }

    /// The slot, made (and its time noted) if this is its first news.
    fn slot_mut(&mut self, seq: u64) -> &mut Slot {
        let now = self.now;
        self.slots.entry(seq).or_insert_with(|| Slot {
            opened: now,
            ..Slot::default()
        })
    }

    /// The primary of view `v`.
    pub fn primary(&self, v: u64) -> &str {
        &self.shops[(v % self.shops.len() as u64) as usize]
    }

    fn is_primary(&self) -> bool {
        self.primary(self.view) == self.me
    }

    /// 2f + 1: two groups this big among 3f + 1 shops share f + 1.
    pub fn quorum(&self) -> usize {
        2 * self.f + 1
    }

    fn others(&self) -> Vec<NodeId> {
        self.shops
            .iter()
            .filter(|s| **s != self.me)
            .cloned()
            .collect()
    }

    /// `body` to `to`, with the tag for `to`.
    fn send(&self, to: &str, body: Body, out: &mut Vec<Effect<Msg>>) {
        let Some(tag) = self.keys.tag(to, &body.text()) else {
            return;
        };
        out.push(Effect::Send {
            to: to.to_string(),
            msg: Msg::Net { body, tag },
        });
    }

    fn to_all(&self, body: &Body, out: &mut Vec<Effect<Msg>>) {
        for s in self.others() {
            self.send(&s, body.clone(), out);
        }
    }

    fn refuse(&mut self, why: &'static str, note: String) -> Effect<Msg> {
        *self.refused.entry(why).or_default() += 1;
        Effect::Note(note)
    }

    /// A customer's count: a request of ours, to the primary.
    fn customer(&mut self, item: String, count: i64) -> Vec<Effect<Msg>> {
        self.took += 1;
        let req = Req {
            by: self.me.clone(),
            n: self.took,
            item,
            count,
        };
        self.waiting.insert(req.n, (req.clone(), self.now));
        let mut out = Vec::new();
        if self.is_primary() {
            self.assign(req, &mut out);
        } else {
            let p = self.primary(self.view).to_string();
            self.send(&p, Body::Request(req), &mut out);
        }
        out
    }

    /// As primary: give `req` a slot (once) and send the pre-prepare.
    fn assign(&mut self, req: Req, out: &mut Vec<Effect<Msg>>) {
        let key = (req.by.clone(), req.n);
        let seq = match self.assigned.get(&key) {
            Some(&s) => s,
            None => {
                self.next_seq += 1;
                self.assigned.insert(key, self.next_seq);
                self.next_seq
            }
        };
        let d = req.digest();
        let body = Body::PrePrepare {
            view: self.view,
            seq,
            digest: d,
            req: req.clone(),
        };
        self.heard = self.heard.max(seq);
        let view = self.view;
        let slot = self.slot_mut(seq);
        if slot.pre.is_none() {
            out.push(Effect::Note(format!(
                "primary of view {view}: {req} goes in slot {seq}"
            )));
            slot.pre = Some((d, req));
            slot.mine.push(body.clone());
        }
        self.to_all(&body, out);
    }

    fn net(
        &mut self,
        from: &str,
        body: Body,
        tag: Bytes32,
    ) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        // [Castro and Liskov, 1999, §5.2]: a message whose tag does not
        // check is dropped
        if !self.keys.check(from, &body.text(), &tag) {
            let n = format!(
                "refused {from}'s message: its tag does not check \
                 against the key {} shares with {from}",
                self.me
            );
            out.push(self.refuse("tag", n));
            return out;
        }
        if let Some((view, seq)) = body.slot() {
            if view != self.view {
                let n = format!(
                    "ignored {from}'s message for view {view}: \
                     this shop is in view {}",
                    self.view
                );
                out.push(self.refuse("view", n));
                return out;
            }
            self.heard = self.heard.max(seq);
        }
        match body {
            Body::Request(req) => {
                if self.is_primary() && req.by == from {
                    self.assign(req, &mut out);
                }
            }
            Body::PrePrepare {
                view,
                seq,
                digest,
                req,
            } => self.pre_prepare(from, view, seq, digest, req, &mut out),
            Body::Prepare { seq, digest, .. } => {
                self.prepare(from, seq, digest, &mut out)
            }
            Body::Commit {
                seq, digest, req, ..
            } => self.commit(from, seq, digest, req, &mut out),
            Body::Ask { seq, .. } => {
                if let Some(c) = self.my_commit(seq) {
                    self.send(from, c, &mut out);
                }
            }
        }
        out
    }

    /// This shop's commit for a slot it has written, to answer an Ask.
    fn my_commit(&self, seq: u64) -> Option<Body> {
        let req = self.ledger.get(&seq)?;
        Some(Body::Commit {
            view: self.view,
            seq,
            digest: req.digest(),
            req: req.clone(),
        })
    }

    fn pre_prepare(
        &mut self,
        from: &str,
        view: u64,
        seq: u64,
        d: Bytes32,
        req: Req,
        out: &mut Vec<Effect<Msg>>,
    ) {
        // [§4.2] a backup accepts a pre-prepare only from the primary of
        // its view ...
        if from != self.primary(view) {
            let n = format!(
                "refused {from}'s pre-prepare: the primary of view \
                 {view} is {}",
                self.primary(view)
            );
            out.push(self.refuse("not primary", n));
            return;
        }
        // ... whose digest is its request's ...
        if d != req.digest() {
            let n = format!(
                "refused {from}'s pre-prepare for slot {seq}: digest {} \
                 is not the digest of {req}",
                short(&d)
            );
            out.push(self.refuse("digest", n));
            return;
        }
        // ... with a sequence number between the water marks ...
        if seq == 0 || seq > WINDOW {
            let n = format!(
                "refused {from}'s pre-prepare: slot {seq} is outside 1 to \
                 {WINDOW}"
            );
            out.push(self.refuse("window", n));
            return;
        }
        // ... if it "has not accepted a pre-prepare message for view v
        // and sequence number n containing a different digest"
        let slot = self.slot_mut(seq);
        if let Some((had, held)) = &slot.pre {
            if *had != d {
                let n = format!(
                    "refused {from}'s second pre-prepare for view {view}, \
                     slot {seq}: it already holds {held} (digest {}), \
                     not {req} (digest {})",
                    short(had),
                    short(&d)
                );
                out.push(self.refuse("second pre-prepare", n));
            }
            return;
        }
        slot.pre = Some((d, req));
        let body = Body::Prepare {
            view,
            seq,
            digest: d,
        };
        let me = self.me.clone();
        let slot = self.slot_mut(seq);
        slot.prepares.insert(me, d);
        slot.mine.push(body.clone());
        self.to_all(&body, out);
        self.progress(seq, out);
    }

    fn prepare(
        &mut self,
        from: &str,
        seq: u64,
        d: Bytes32,
        out: &mut Vec<Effect<Msg>>,
    ) {
        // [§4.2] prepared counts "2f prepares from different backups": the
        // primary's word is its pre-prepare
        if from == self.primary(self.view) {
            let n = format!(
                "refused {from}'s prepare for slot {seq}: {from} is the \
                 primary, whose pre-prepare is its word"
            );
            out.push(self.refuse("prepare from primary", n));
            return;
        }
        let slot = self.slot_mut(seq);
        match slot.prepares.get(from) {
            Some(had) if *had != d => {
                let n = format!(
                    "refused {from}'s second prepare for slot {seq}: digest \
                     {}, after {}",
                    short(&d),
                    short(had)
                );
                out.push(self.refuse("second vote", n));
                return;
            }
            Some(_) => return,
            None => {}
        }
        slot.prepares.insert(from.to_string(), d);
        self.progress(seq, out);
    }

    fn commit(
        &mut self,
        from: &str,
        seq: u64,
        d: Bytes32,
        req: Req,
        out: &mut Vec<Effect<Msg>>,
    ) {
        if d != req.digest() {
            let n = format!(
                "refused {from}'s commit for slot {seq}: digest {} is not \
                 the digest of {req}",
                short(&d)
            );
            out.push(self.refuse("digest", n));
            return;
        }
        let slot = self.slot_mut(seq);
        match slot.commits.get(from) {
            Some((had, _)) if *had != d => {
                let n = format!(
                    "refused {from}'s second commit for slot {seq}: digest \
                     {}, after {}",
                    short(&d),
                    short(had)
                );
                out.push(self.refuse("second vote", n));
                return;
            }
            Some(_) => return,
            None => {}
        }
        slot.commits.insert(from.to_string(), (d, req));
        self.progress(seq, out);
    }

    /// After anything new for `seq`: prepared? written?
    fn progress(&mut self, seq: u64, out: &mut Vec<Effect<Msg>>) {
        if self.ledger.contains_key(&seq) {
            return;
        }
        let (q, view, me) = (self.quorum(), self.view, self.me.clone());
        let Some(slot) = self.slots.get_mut(&seq) else {
            return;
        };
        if let Some((d, req)) = slot.pre.clone()
            && !slot.prepared
        {
            let backing = slot.prepares.values().filter(|x| **x == d).count();
            // [§4.2] prepared: the pre-prepare and 2f matching prepares
            if backing >= q - 1 {
                slot.prepared = true;
                out.push(Effect::Note(format!(
                    "prepared slot {seq}: the pre-prepare and {backing} \
                     matching prepares, {req}"
                )));
                let body = Body::Commit {
                    view,
                    seq,
                    digest: d,
                    req: req.clone(),
                };
                slot.commits.insert(me, (d, req));
                slot.mine.push(body.clone());
                self.to_all(&body, out);
            }
        }
        let Some(slot) = self.slots.get(&seq) else {
            return;
        };
        // the digest with the most commits, and how many
        let mut tally: BTreeMap<Bytes32, (usize, &Req)> = BTreeMap::new();
        for (d, r) in slot.commits.values() {
            tally.entry(*d).or_insert((0, r)).0 += 1;
        }
        let Some((d, (count, req))) = tally.iter().max_by_key(|(_, (c, _))| *c)
        else {
            return;
        };
        if *count < q {
            return;
        }
        let mine = slot.pre.as_ref().map(|(p, _)| p);
        let how = if slot.prepared && mine == Some(d) {
            // [§4.2] committed-local: prepared, and 2f + 1 matching commits
            format!("{count} matching commits")
        } else {
            // [§4.2] committed(m, v, n): 2f + 1 commits hold at least
            // f + 1 from correct shops, each prepared
            format!(
                "{count} matching commits, without its own prepare: at \
                 least {} of them come from correct shops, each prepared",
                self.f + 1
            )
        };
        let req = (*req).clone();
        self.write(seq, req, how, out);
    }

    fn write(
        &mut self,
        seq: u64,
        req: Req,
        how: String,
        out: &mut Vec<Effect<Msg>>,
    ) {
        out.push(Effect::Note(format!("writes line {seq}: {req} ({how})")));
        if req.by == self.me && self.waiting.remove(&req.n).is_some() {
            out.push(Effect::Send {
                to: "customer".into(),
                msg: Msg::Written {
                    req: req.clone(),
                    line: seq,
                },
            });
        }
        self.ledger.insert(seq, req);
    }

    /// Every RESEND ms: for every slot heard of at least RESEND ago and
    /// not written, this shop's own messages again and a question; and
    /// every request of ours waiting that long, to the primary again.
    fn resend(&mut self) -> Vec<Effect<Msg>> {
        let mut out = vec![Effect::SetTimer {
            id: 1,
            after: RESEND,
        }];
        let old = |t: Millis| t + RESEND <= self.now;
        let open: Vec<(u64, Vec<Body>)> = self
            .slots
            .iter()
            .filter(|(seq, s)| !self.ledger.contains_key(seq) && old(s.opened))
            .map(|(seq, s)| (*seq, s.mine.clone()))
            .collect();
        for (seq, mine) in open {
            for body in mine {
                self.to_all(&body, &mut out);
            }
            let ask = Body::Ask {
                view: self.view,
                seq,
            };
            self.to_all(&ask, &mut out);
        }
        let waiting: Vec<Req> = self
            .waiting
            .values()
            .filter(|(_, t)| old(*t))
            .map(|(r, _)| r.clone())
            .collect();
        for req in waiting {
            if self.is_primary() {
                self.assign(req, &mut out);
            } else {
                let p = self.primary(self.view).to_string();
                self.send(&p, Body::Request(req), &mut out);
            }
        }
        out
    }
}

impl Node for Pbft {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        self.now = now;
        match input {
            Input::Start => vec![Effect::SetTimer {
                id: 1,
                after: RESEND,
            }],
            Input::Timer(_) => self.resend(),
            Input::Message {
                msg: Msg::Customer { item, count },
                ..
            } => self.customer(item, count),
            Input::Message {
                from,
                msg: Msg::Net { body, tag },
            } => self.net(&from, body, tag),
            Input::Message { .. } => Vec::new(),
        }
    }

    fn status(&self) -> String {
        let lines: Vec<String> = self
            .ledger
            .iter()
            .map(|(l, r)| format!("{l}: {r}"))
            .collect();
        let lines = if lines.is_empty() {
            "nothing written".to_string()
        } else {
            lines.join("; ")
        };
        format!("view {}; {lines}", self.view)
    }
}

/// The shops' names as NodeIds, in the book's order.
pub fn shops() -> Vec<NodeId> {
    SHOPS.map(String::from).to_vec()
}

/// The slots any two of `shops` wrote differently: (line, a, b, what a
/// wrote, what b wrote).
pub fn disagreements<'a>(
    ledgers: impl Iterator<Item = (&'a str, &'a BTreeMap<u64, Req>)>,
) -> Vec<(u64, String, String, Req, Req)> {
    let all: Vec<(&str, &BTreeMap<u64, Req>)> = ledgers.collect();
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, (a, la)) in all.iter().enumerate() {
        for (b, lb) in &all[i + 1..] {
            for (line, ra) in la.iter() {
                if let Some(rb) = lb.get(line)
                    && ra != rb
                    && seen.insert(*line)
                {
                    out.push((
                        *line,
                        a.to_string(),
                        b.to_string(),
                        ra.clone(),
                        rb.clone(),
                    ));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop(me: &str, view: u64) -> Pbft {
        let keys = Keys::new("swaledale", me, &shops());
        Pbft::new(me, &shops(), 1, keys, view).expect("four shops")
    }

    fn net(from: &str, to: &str, body: Body) -> Input<Msg> {
        let keys = Keys::new("swaledale", from, &shops());
        let tag = keys.tag(to, &body.text()).unwrap_or([0; 32]);
        Input::Message {
            from: from.into(),
            msg: Msg::Net { body, tag },
        }
    }

    fn req(by: &str, count: i64) -> Req {
        Req {
            by: by.into(),
            n: 1,
            item: "flour".into(),
            count,
        }
    }

    fn pre(view: u64, r: &Req) -> Body {
        Body::PrePrepare {
            view,
            seq: 1,
            digest: r.digest(),
            req: r.clone(),
        }
    }

    fn notes(out: &[Effect<Msg>]) -> Vec<String> {
        out.iter()
            .filter_map(|e| match e {
                Effect::Note(n) => Some(n.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn three_shops_cannot_survive_one_liar() {
        let three: Vec<NodeId> =
            ["ruth", "alan", "gary"].map(String::from).to_vec();
        let keys = Keys::new("swaledale", "ruth", &three);
        let e = Pbft::new("ruth", &three, 1, keys, 0).err();
        assert!(e.unwrap_or_default().contains("3f + 1 = 4"));
    }

    #[test]
    fn a_message_whose_tag_does_not_check_is_refused() {
        let mut ruth = shop("ruth", 3);
        let r = req("gary", 12);
        // gary's tag for 12, the count changed to 14 after it was made
        let Input::Message {
            msg: Msg::Net { tag, .. },
            ..
        } = net("gary", "ruth", pre(3, &r))
        else {
            panic!("a message")
        };
        let r14 = req("gary", 14);
        let out = ruth.handle(
            0,
            Input::Message {
                from: "gary".into(),
                msg: Msg::Net {
                    body: pre(3, &r14),
                    tag,
                },
            },
        );
        assert!(notes(&out)[0].contains("its tag does not check"));
        assert_eq!(ruth.refused.get("tag"), Some(&1));
    }

    #[test]
    fn a_second_different_pre_prepare_for_a_slot_is_refused() {
        let mut ruth = shop("ruth", 3);
        ruth.handle(0, net("gary", "ruth", pre(3, &req("gary", 12))));
        let out = ruth.handle(1, net("gary", "ruth", pre(3, &req("gary", 14))));
        assert!(notes(&out)[0].contains("second pre-prepare"));
        // the same one again is no news, and no refusal
        let out = ruth.handle(2, net("gary", "ruth", pre(3, &req("gary", 12))));
        assert!(notes(&out).is_empty());
    }

    #[test]
    fn a_pre_prepare_from_a_backup_is_refused() {
        let mut ruth = shop("ruth", 0);
        let out = ruth.handle(0, net("gary", "ruth", pre(0, &req("gary", 1))));
        assert!(notes(&out)[0].contains("the primary of view 0 is ruth"));
    }

    #[test]
    fn a_prepare_from_the_primary_is_refused() {
        let mut ruth = shop("ruth", 3);
        let d = req("gary", 12).digest();
        let p = Body::Prepare {
            view: 3,
            seq: 1,
            digest: d,
        };
        let out = ruth.handle(0, net("gary", "ruth", p));
        assert!(notes(&out)[0].contains("is the primary"));
    }

    #[test]
    fn a_digest_that_is_not_the_request_s_is_refused() {
        let mut ruth = shop("ruth", 3);
        let mut bad = pre(3, &req("gary", 12));
        if let Body::PrePrepare { digest, .. } = &mut bad {
            *digest = req("gary", 14).digest();
        }
        let out = ruth.handle(0, net("gary", "ruth", bad));
        assert!(notes(&out)[0].contains("is not the digest of"));
    }

    #[test]
    fn prepared_after_the_pre_prepare_and_2f_prepares() {
        let mut alan = shop("alan", 0);
        let r = req("ruth", 12);
        alan.handle(0, net("ruth", "alan", pre(0, &r)));
        let p = Body::Prepare {
            view: 0,
            seq: 1,
            digest: r.digest(),
        };
        let out = alan.handle(1, net("jess", "alan", p));
        assert!(notes(&out)[0].starts_with("prepared slot 1"));
        let commit = |from: &str| {
            let c = Body::Commit {
                view: 0,
                seq: 1,
                digest: r.digest(),
                req: r.clone(),
            };
            net(from, "alan", c)
        };
        alan.handle(2, commit("ruth"));
        assert!(alan.ledger().is_empty(), "2 commits are not 2f + 1");
        alan.handle(3, commit("jess"));
        assert_eq!(alan.ledger().get(&1), Some(&r));
    }

    #[test]
    fn a_shop_told_another_count_writes_what_2f_plus_1_commit() {
        let mut jess = shop("jess", 3);
        let r12 = req("gary", 12);
        jess.handle(0, net("gary", "jess", pre(3, &req("gary", 14))));
        for (t, from) in ["ruth", "alan", "gary"].iter().enumerate() {
            let c = Body::Commit {
                view: 3,
                seq: 1,
                digest: r12.digest(),
                req: r12.clone(),
            };
            jess.handle(t as u64, net(from, "jess", c));
        }
        assert_eq!(jess.ledger().get(&1), Some(&r12));
    }

    #[test]
    fn two_ledgers_that_differ_are_found() {
        let mut a = BTreeMap::new();
        let mut b = BTreeMap::new();
        a.insert(1, req("gary", 12));
        b.insert(1, req("gary", 14));
        let d = disagreements([("ruth", &a), ("jess", &b)].into_iter());
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0, 1);
    }
}
