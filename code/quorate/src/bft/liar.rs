//! Chapter 10: Gary's shop, the liar. Inside it runs the same PBFT code as
//! every other shop; this wrapper changes some of what it sends, before
//! `until`. It changes only what Gary's own shop could make: his own
//! requests' counts, his own votes, his own tags. Every lie is noted in
//! the trace, so a run shows what each correct shop was told.
//!
//!   tell     scripted: to these shops, every message about his own
//!            requests carries the count plus this much
//!   again    scripted: after a pre-prepare to these shops, a second one
//!            for the same slot with the count plus 2
//!   retouch  scripted: his first commit to these shops is changed after
//!            its tag was made
//!   and, drawn from the seed for each message (percent): silent (the
//!   message is not sent), fiddle (another count, with a tag that checks),
//!   retouch (another count, the old tag), again (a second pre-prepare).

use std::collections::{BTreeMap, BTreeSet};

use super::auth::Keys;
use super::pbft::{Body, Msg, Pbft, Req};
use crate::node::{Effect, Input, Millis, Node, NodeId};
use crate::rng::Stream;

/// How Gary lies, and until when.
#[derive(Clone, Debug, Default)]
pub struct Lies {
    /// no lie at or after this time (ms)
    pub until: Millis,
    pub tell: BTreeMap<NodeId, i64>,
    pub again: BTreeSet<NodeId>,
    pub retouch: BTreeSet<NodeId>,
    pub silent_pct: u64,
    pub fiddle_pct: u64,
    pub retouch_pct: u64,
    pub again_pct: u64,
}

/// Gary's shop: PBFT inside, lies on the way out.
pub struct Liar {
    pub node: Pbft,
    keys: Keys,
    lies: Lies,
    rng: Stream,
    /// shops whose first commit was retouched already
    retouched: BTreeSet<NodeId>,
    /// how many messages were changed, sent twice or kept back
    pub told: u64,
}

impl Liar {
    pub fn new(node: Pbft, keys: Keys, lies: Lies, rng: Stream) -> Liar {
        Liar {
            node,
            keys,
            lies,
            rng,
            retouched: BTreeSet::new(),
            told: 0,
        }
    }

    /// `body` with `req`'s count moved by `by`, and the digest to match.
    fn moved(body: &Body, req: &Req, by: i64) -> Body {
        let mut r = req.clone();
        r.count += by;
        let d = r.digest();
        match body {
            Body::PrePrepare { view, seq, .. } => Body::PrePrepare {
                view: *view,
                seq: *seq,
                digest: d,
                req: r,
            },
            Body::Prepare { view, seq, .. } => Body::Prepare {
                view: *view,
                seq: *seq,
                digest: d,
            },
            Body::Commit { view, seq, .. } => Body::Commit {
                view: *view,
                seq: *seq,
                digest: d,
                req: r,
            },
            other => other.clone(),
        }
    }

    /// The request a message is about, if Gary may change its count: his
    /// own requests in a pre-prepare (a request carries its customer's
    /// signature in PBFT, which quorate leaves out), any in his votes.
    fn about(&self, body: &Body) -> Option<Req> {
        match body {
            Body::PrePrepare { req, .. } if req.by == self.node.me() => {
                Some(req.clone())
            }
            Body::Commit { req, .. } => Some(req.clone()),
            Body::Prepare { seq, .. } => self
                .node
                .slot(*seq)
                .and_then(|s| s.pre.as_ref().map(|p| p.1.clone())),
            _ => None,
        }
    }

    fn sealed(&self, to: &str, body: Body) -> Effect<Msg> {
        let tag = self.keys.tag(to, &body.text()).unwrap_or([0; 32]);
        Effect::Send {
            to: to.to_string(),
            msg: Msg::Net { body, tag },
        }
    }

    fn lie(
        &mut self,
        to: NodeId,
        body: Body,
        tag: [u8; 32],
    ) -> Vec<Effect<Msg>> {
        let me = self.node.me().to_string();
        // every draw for every message, so one kind of lie never moves
        // another's numbers
        let silent = self.rng.chance(self.lies.silent_pct);
        let fiddle = self.rng.chance(self.lies.fiddle_pct);
        let retouch = self.rng.chance(self.lies.retouch_pct);
        let again = self.rng.chance(self.lies.again_pct);
        let by = self.rng.between(1, 5) as i64;
        let honest_copy = Effect::Send {
            to: to.clone(),
            msg: Msg::Net {
                body: body.clone(),
                tag,
            },
        };
        let is_pre = matches!(body, Body::PrePrepare { .. });
        let is_commit = matches!(body, Body::Commit { .. });
        let req = self.about(&body);
        if silent {
            self.told += 1;
            return vec![Effect::Note(format!(
                "{me} keeps back its {} to {to}",
                kind(&body)
            ))];
        }
        let Some(req) = req else {
            return vec![honest_copy];
        };
        let mine = req.by == me;
        if let Some(by) = self.lies.tell.get(&to).copied().filter(|_| mine) {
            self.told += 1;
            let b = Liar::moved(&body, &req, by);
            return vec![
                Effect::Note(format!(
                    "{me} lies to {to} in its {}: {} = {}, not {}",
                    kind(&body),
                    req.item,
                    req.count + by,
                    req.count
                )),
                self.sealed(&to, b),
            ];
        }
        let script_retouch = is_commit
            && self.lies.retouch.contains(&to)
            && self.retouched.insert(to.clone());
        if script_retouch || retouch {
            self.told += 1;
            let b = Liar::moved(&body, &req, by);
            return vec![
                Effect::Note(format!(
                    "{me} changes its {} to {to} after tagging it: {} = {}, \
                     not {}",
                    kind(&body),
                    req.item,
                    req.count + by,
                    req.count
                )),
                Effect::Send {
                    to,
                    msg: Msg::Net { body: b, tag },
                },
            ];
        }
        if (is_pre && self.lies.again.contains(&to)) || (is_pre && again) {
            self.told += 1;
            let step = if self.lies.again.contains(&to) { 2 } else { by };
            let b = Liar::moved(&body, &req, step);
            return vec![
                honest_copy,
                Effect::Note(format!(
                    "{me} lies to {to}: a second pre-prepare for the slot, \
                     {} = {}",
                    req.item,
                    req.count + step
                )),
                self.sealed(&to, b),
            ];
        }
        if fiddle {
            self.told += 1;
            let b = Liar::moved(&body, &req, by);
            return vec![
                Effect::Note(format!(
                    "{me} lies to {to} in its {}: {} = {}, not {}",
                    kind(&body),
                    req.item,
                    req.count + by,
                    req.count
                )),
                self.sealed(&to, b),
            ];
        }
        vec![honest_copy]
    }
}

impl Node for Liar {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let out = self.node.handle(now, input);
        if now >= self.lies.until {
            return out;
        }
        let mut lied = Vec::new();
        for e in out {
            match e {
                Effect::Send {
                    to,
                    msg: Msg::Net { body, tag },
                } => lied.extend(self.lie(to, body, tag)),
                other => lied.push(other),
            }
        }
        lied
    }

    fn status(&self) -> String {
        self.node.status()
    }
}

/// A message's kind, for the trace.
fn kind(b: &Body) -> &'static str {
    match b {
        Body::Request(_) => "request",
        Body::PrePrepare { .. } => "pre-prepare",
        Body::Prepare { .. } => "prepare",
        Body::Commit { .. } => "commit",
        Body::Ask { .. } => "question",
    }
}

/// One of the four shops in a run: a correct one, or Gary's.
pub enum Shop {
    Correct(Pbft),
    Liar(Liar),
}

impl Shop {
    pub fn pbft(&self) -> &Pbft {
        match self {
            Shop::Correct(p) => p,
            Shop::Liar(l) => &l.node,
        }
    }

    pub fn is_liar(&self) -> bool {
        matches!(self, Shop::Liar(_))
    }
}

impl Node for Shop {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        match self {
            Shop::Correct(p) => p.handle(now, input),
            Shop::Liar(l) => l.handle(now, input),
        }
    }

    fn status(&self) -> String {
        self.pbft().status()
    }
}
