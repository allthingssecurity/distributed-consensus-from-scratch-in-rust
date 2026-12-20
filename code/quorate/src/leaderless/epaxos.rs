//! Chapter 9: EPaxos*, the fixed and simpler Egalitarian Paxos
//! (Ryabinin, Gotsman and Sutra, "Making Democracy Work", OPODIS 2025,
//! arXiv 2511.02743; the line numbers below are its Figures 1, 3 and 5).
//!
//! Any shop takes a customer's request and becomes its command leader (the
//! paper's initial coordinator). It names the command (`ruth.3`), lists the
//! conflicting commands it holds (the dependencies), and sends both to
//! every shop in a PreAccept. Each shop adds the conflicting commands it
//! holds and answers. With n shops, f of which may crash, and e = ⌈(f+1)/2⌉:
//!
//!   fast path  the first n - f answers (the leader's own among them) all
//!              agree with the leader's list, and there are at least n - e
//!              of them: commit at once, one round trip.
//!   slow path  otherwise: the union of the lists, accepted by n - f shops
//!              (as Paxos's phase 2), then commit. Two round trips.
//!
//! For five shops, f = 2 and e = 2: three answers decide, and three that
//! agree commit on the fast path.
//!
//! A shop executes a committed command once every command it depends on,
//! and every one they depend on, is committed: the strongly connected
//! components of that graph, dependencies first, each component in name
//! order (Figure 1).
//!
//! A shop that sees a command wait too long recovers it at a ballot of its
//! own (Figure 5): it asks every shop, and from the first n - f answers
//! finishes a commit or an accept it finds, or proposes Nop (nothing) if
//! the command cannot have taken the fast path, or else validates: it asks
//! those shops for commands that would stand against the command's
//! dependencies, and waits for them if it must. A command that ends as Nop
//! is not done; its customer is told so (Maelstrom's error 11).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::{Id, id_from, ids_from, ids_json, key, set};
use crate::json::Json;
use crate::maelstrom::{Wire, int, kind};
use crate::node::{Effect, Input, Millis, Node, NodeId};
use crate::raft::kv::{self, Kv};
use crate::rng::Stream;

/// A ballot: 0 is the command leader's; a recovering shop takes the next
/// one it owns (shop k of n owns k + 1, k + 1 + n, ...).
pub type Ballot = u64;

/// What a command holds: a customer's request, or Nop, which a recovery
/// puts in when the request cannot be kept. Nop conflicts with everything
/// and is never executed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Nop,
    Kv(Kv),
}

impl Cmd {
    pub fn conflicts(&self, req: &Kv) -> bool {
        match self {
            Cmd::Nop => true,
            Cmd::Kv(k) => super::conflict(k, req),
        }
    }
}

impl fmt::Display for Cmd {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Cmd::Nop => write!(f, "Nop"),
            Cmd::Kv(k) => write!(f, "{k}"),
        }
    }
}

/// How far a command has got at one shop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    #[default]
    Initial,
    PreAccepted,
    Accepted,
    Committed,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Initial => "initial",
            Phase::PreAccepted => "pre-accepted",
            Phase::Accepted => "accepted",
            Phase::Committed => "committed",
        }
    }

    fn parse(s: &str) -> Result<Phase, String> {
        Ok(match s {
            "initial" => Phase::Initial,
            "pre-accepted" => Phase::PreAccepted,
            "accepted" => Phase::Accepted,
            "committed" => Phase::Committed,
            _ => return Err(format!("{s:?} is not a phase")),
        })
    }
}

/// One command as one shop holds it (the paper's arrays, one entry each).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inst {
    /// the ballot this shop has joined
    pub bal: Ballot,
    /// the ballot it last accepted at
    pub abal: Ballot,
    pub phase: Phase,
    pub cmd: Option<Cmd>,
    pub dep: BTreeSet<Id>,
    /// the request and dependencies the command leader first sent
    pub init_cmd: Option<Kv>,
    pub init_dep: BTreeSet<Id>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// a customer's request or its answer
    Kv(Kv),
    PreAccept {
        id: Id,
        cmd: Kv,
        deps: BTreeSet<Id>,
    },
    PreAcceptOk {
        id: Id,
        deps: BTreeSet<Id>,
    },
    Accept {
        b: Ballot,
        id: Id,
        cmd: Cmd,
        deps: BTreeSet<Id>,
    },
    AcceptOk {
        b: Ballot,
        id: Id,
    },
    Commit {
        b: Ballot,
        id: Id,
        cmd: Cmd,
        deps: BTreeSet<Id>,
    },
    Recover {
        b: Ballot,
        id: Id,
    },
    RecoverOk {
        b: Ballot,
        id: Id,
        abal: Ballot,
        cmd: Option<Cmd>,
        deps: BTreeSet<Id>,
        init_deps: BTreeSet<Id>,
        phase: Phase,
    },
    Validate {
        b: Ballot,
        id: Id,
        cmd: Kv,
        deps: BTreeSet<Id>,
    },
    /// the commands this shop holds that would stand against the one
    /// being recovered (line 86), with their phase here
    ValidateOk {
        b: Ballot,
        id: Id,
        against: Vec<(Id, Phase)>,
    },
    /// a recovery of `id` waits; `k` shops pre-accepted it unchanged
    Waiting {
        id: Id,
        k: u64,
    },
}

fn against_text(v: &[(Id, Phase)]) -> String {
    let w: Vec<String> =
        v.iter().map(|(i, p)| format!("{i} {}", p.name())).collect();
    format!("{{{}}}", w.join(", "))
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Kv(k) => write!(f, "{k}"),
            Msg::PreAccept { id, cmd, deps } => {
                write!(f, "PreAccept {id} ({cmd}), deps {}", set(deps))
            }
            Msg::PreAcceptOk { id, deps } => {
                write!(f, "PreAcceptOK {id}, deps {}", set(deps))
            }
            Msg::Accept { b, id, cmd, deps } => write!(
                f,
                "Accept {id} at ballot {b} ({cmd}), deps {}",
                set(deps)
            ),
            Msg::AcceptOk { b, id } => write!(f, "AcceptOK {id} at ballot {b}"),
            Msg::Commit { id, cmd, deps, .. } => {
                write!(f, "Commit {id} ({cmd}), deps {}", set(deps))
            }
            Msg::Recover { b, id } => write!(f, "Recover {id} at ballot {b}"),
            Msg::RecoverOk {
                b,
                id,
                abal,
                cmd,
                deps,
                phase,
                ..
            } => {
                let c =
                    cmd.as_ref().map_or("nothing".into(), |c| c.to_string());
                write!(
                    f,
                    "RecoverOK {id} at ballot {b}: {} ({c}), deps {}",
                    phase.name(),
                    set(deps)
                )?;
                match phase {
                    Phase::Accepted | Phase::Committed => {
                        write!(f, ", accepted at ballot {abal}")
                    }
                    _ => Ok(()),
                }
            }
            Msg::Validate { b, id, cmd, deps } => write!(
                f,
                "Validate {id} at ballot {b} ({cmd}), deps {}",
                set(deps)
            ),
            Msg::ValidateOk { b, id, against } => write!(
                f,
                "ValidateOK {id} at ballot {b}, against it {}",
                against_text(against)
            ),
            Msg::Waiting { id, k } => write!(f, "Waiting {id}, {k}"),
        }
    }
}

/// How long a shop lets a command wait before it recovers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// a command not committed this long after a shop last heard of it
    /// is recovered (plus a draw from 0 to this again, so that two shops
    /// seldom start at once)
    pub patience: Millis,
    /// how often the shop looks
    pub tick: Millis,
}

impl Timing {
    /// The simulator's calm network and Maelstrom's: a few ms a message.
    pub const NEAR: Timing = Timing {
        patience: 300,
        tick: 50,
    };
    /// The world lab: round trips up to 400 ms.
    pub const WORLD: Timing = Timing {
        patience: 2_000,
        tick: 100,
    };
}

/// For n shops: f, the most that may crash, and e, the most that may
/// crash with the fast path still open (§4 of the paper: n ≥ 2e + f - 1).
pub fn tolerates(n: usize) -> (usize, usize) {
    let f = (n - 1) / 2;
    let e = (f + 2) / 2;
    (f, e)
}

#[derive(Clone, Debug)]
struct RecOk {
    abal: Ballot,
    cmd: Option<Cmd>,
    deps: BTreeSet<Id>,
    init_deps: BTreeSet<Id>,
    phase: Phase,
}

#[derive(Clone, Debug)]
enum Stage {
    Gather,
    Validate {
        c: Kv,
        d: BTreeSet<Id>,
        r_max: usize,
        oks: BTreeMap<NodeId, Vec<(Id, Phase)>>,
    },
    Wait {
        c: Kv,
        d: BTreeSet<Id>,
        against: BTreeSet<Id>,
    },
}

#[derive(Clone, Debug)]
struct Recovery {
    b: Ballot,
    q: Vec<NodeId>,
    oks: BTreeMap<NodeId, RecOk>,
    stage: Stage,
}

/// One shop running EPaxos*.
pub struct EPaxos {
    me: NodeId,
    all: Vec<NodeId>,
    f: usize,
    e: usize,
    timing: Timing,
    rng: Stream,
    /// this shop's count of the commands it has named
    next: u64,
    inst: BTreeMap<Id, Inst>,
    /// command leader: the PreAcceptOKs so far
    pre: BTreeMap<Id, BTreeMap<NodeId, BTreeSet<Id>>>,
    /// the AcceptOKs so far, for a ballot
    acc: BTreeMap<Id, (Ballot, BTreeSet<NodeId>)>,
    rec: BTreeMap<Id, Recovery>,
    /// Waiting messages heard: command -> the largest k
    heard: BTreeMap<Id, u64>,
    /// a command not yet committed: when to recover it
    due: BTreeMap<Id, Millis>,
    store: BTreeMap<i64, i64>,
    executed: BTreeSet<Id>,
    order: Vec<(Id, Millis)>,
    /// customers waiting here: command -> (customer, request, since)
    waiting: BTreeMap<Id, (NodeId, i64, Millis)>,
    /// timers from before a restart are ignored
    epoch: u64,
    fast: u64,
    slow: u64,
}

impl EPaxos {
    pub fn new(
        me: &str,
        all: &[NodeId],
        timing: Timing,
        rng: Stream,
    ) -> EPaxos {
        let mut all = all.to_vec();
        all.sort();
        let (f, e) = tolerates(all.len());
        EPaxos {
            me: me.to_string(),
            all,
            f,
            e,
            timing,
            rng,
            next: 0,
            inst: BTreeMap::new(),
            pre: BTreeMap::new(),
            acc: BTreeMap::new(),
            rec: BTreeMap::new(),
            heard: BTreeMap::new(),
            due: BTreeMap::new(),
            store: BTreeMap::new(),
            executed: BTreeSet::new(),
            order: Vec::new(),
            waiting: BTreeMap::new(),
            epoch: 0,
            fast: 0,
            slow: 0,
        }
    }

    /// Every command this shop holds.
    pub fn commands(&self) -> &BTreeMap<Id, Inst> {
        &self.inst
    }

    /// The commands this shop has executed, in order, with when.
    pub fn order(&self) -> &[(Id, Millis)] {
        &self.order
    }

    /// The store, as executed here.
    pub fn store(&self) -> &BTreeMap<i64, i64> {
        &self.store
    }

    /// How many of this shop's own commands took the fast path and the
    /// slow path.
    pub fn paths(&self) -> (u64, u64) {
        (self.fast, self.slow)
    }

    pub fn is_executed(&self, id: &Id) -> bool {
        self.executed.contains(id)
    }

    fn n(&self) -> usize {
        self.all.len()
    }

    fn note(text: String) -> Effect<Msg> {
        Effect::Note(text)
    }

    /// The next ballot this shop owns above `above`.
    fn my_ballot(&self, above: Ballot) -> Ballot {
        let n = self.n() as u64;
        let k = self.all.iter().position(|s| *s == self.me).unwrap_or(0) as u64;
        let mut b = k + 1;
        while b <= above {
            b += n;
        }
        b
    }

    fn wait_more(&mut self, now: Millis, id: &Id) {
        let p = self.timing.patience;
        let at = now + p + self.rng.between(0, p);
        self.due.insert(id.clone(), at);
    }

    /// A message to `to`: one to itself is taken at once (the paper's
    /// "self-addressed messages are delivered immediately").
    fn send(
        &mut self,
        now: Millis,
        to: &str,
        msg: Msg,
        out: &mut Vec<Effect<Msg>>,
    ) {
        if to == self.me {
            let me = self.me.clone();
            self.receive(now, &me, msg, out);
        } else {
            out.push(Effect::Send {
                to: to.to_string(),
                msg,
            });
        }
    }

    /// A message to every shop, itself first, so that what it writes to
    /// its disk is there before the others hear of it.
    fn send_all(&mut self, now: Millis, msg: Msg, out: &mut Vec<Effect<Msg>>) {
        let me = self.me.clone();
        self.receive(now, &me, msg.clone(), out);
        for s in self.all.clone() {
            if s != self.me {
                out.push(Effect::Send {
                    to: s,
                    msg: msg.clone(),
                });
            }
        }
    }

    fn persist(&self, id: &Id, out: &mut Vec<Effect<Msg>>) {
        let Some(x) = self.inst.get(id) else { return };
        out.push(Effect::Persist {
            text: format!("{}\n", record(id, x)),
            whole: false,
        });
    }

    /// The commands this shop holds that conflict with `req` (lines 10, 16).
    fn conflicting(&self, id: &Id, req: &Kv) -> BTreeSet<Id> {
        self.inst
            .iter()
            .filter(|(j, x)| {
                *j != id && x.cmd.as_ref().is_some_and(|c| c.conflicts(req))
            })
            .map(|(j, _)| j.clone())
            .collect()
    }

    /// A customer's request: this shop becomes its command leader (8-10).
    fn submit(
        &mut self,
        now: Millis,
        from: &str,
        req: Kv,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let Some(rid) = kv::request_id(&req) else {
            return;
        };
        self.next += 1;
        let id = Id::new(&self.me, self.next);
        let deps = self.conflicting(&id, &req);
        out.push(Self::note(format!(
            "takes {req} as {id}, deps {}",
            set(&deps)
        )));
        self.waiting
            .insert(id.clone(), (from.to_string(), rid, now));
        self.send_all(now, Msg::PreAccept { id, cmd: req, deps }, out);
    }

    fn receive(
        &mut self,
        now: Millis,
        from: &str,
        msg: Msg,
        out: &mut Vec<Effect<Msg>>,
    ) {
        match msg {
            Msg::Kv(req) => self.submit(now, from, req, out),
            Msg::PreAccept { id, cmd, deps } => {
                self.pre_accept(now, from, id, cmd, deps, out)
            }
            Msg::PreAcceptOk { id, deps } => {
                self.pre_accept_ok(now, from, id, deps, out)
            }
            Msg::Accept { b, id, cmd, deps } => {
                self.accept(now, from, b, id, cmd, deps, out)
            }
            Msg::AcceptOk { b, id } => self.accept_ok(now, from, b, id, out),
            Msg::Commit { id, cmd, deps, .. } => {
                self.commit(now, id, cmd, deps, out)
            }
            Msg::Recover { b, id } => self.recover_asked(now, from, b, id, out),
            Msg::RecoverOk {
                b,
                id,
                abal,
                cmd,
                deps,
                init_deps,
                phase,
            } => {
                let ok = RecOk {
                    abal,
                    cmd,
                    deps,
                    init_deps,
                    phase,
                };
                self.recover_ok(now, from, b, id, ok, out)
            }
            Msg::Validate { b, id, cmd, deps } => {
                self.validate(now, from, b, id, cmd, deps, out)
            }
            Msg::ValidateOk { b, id, against } => {
                self.validate_ok(now, from, b, id, against, out)
            }
            Msg::Waiting { id, k } => {
                let h = self.heard.entry(id).or_insert(0);
                *h = (*h).max(k);
                self.recheck(now, out);
            }
        }
    }

    /// Lines 11-18: add the conflicting commands this shop holds.
    fn pre_accept(
        &mut self,
        now: Millis,
        from: &str,
        id: Id,
        c: Kv,
        d: BTreeSet<Id>,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let x = self.inst.get(&id).cloned().unwrap_or_default();
        if x.bal != 0 || x.phase != Phase::Initial {
            return;
        }
        let mut dep = d.clone();
        dep.extend(self.conflicting(&id, &c));
        let x = self.inst.entry(id.clone()).or_default();
        x.cmd = Some(Cmd::Kv(c.clone()));
        x.init_cmd = Some(c);
        x.init_dep = d;
        x.dep = dep.clone();
        x.phase = Phase::PreAccepted;
        self.persist(&id, out);
        self.wait_more(now, &id);
        self.send(now, from, Msg::PreAcceptOk { id, deps: dep }, out);
    }

    /// Lines 19-25: the first n - f answers decide the path.
    fn pre_accept_ok(
        &mut self,
        now: Millis,
        from: &str,
        id: Id,
        d: BTreeSet<Id>,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let Some(x) = self.inst.get(&id).cloned() else {
            return;
        };
        if id.by != self.me || x.bal != 0 || x.phase != Phase::PreAccepted {
            return;
        }
        let got = self.pre.entry(id.clone()).or_default();
        got.insert(from.to_string(), d);
        if got.len() < self.n() - self.f {
            return;
        }
        let Some(got) = self.pre.remove(&id) else {
            return;
        };
        let same = got.len() >= self.n() - self.e
            && got.values().all(|d| *d == x.init_dep);
        let deps: BTreeSet<Id> = got.values().flatten().cloned().collect();
        let Some(cmd) = x.cmd else { return };
        if same {
            self.fast += 1;
            out.push(Self::note(format!(
                "{id}: fast path, {} of {} agree on deps {}",
                got.len(),
                self.n(),
                set(&deps)
            )));
            self.send_all(
                now,
                Msg::Commit {
                    b: 0,
                    id,
                    cmd,
                    deps,
                },
                out,
            );
        } else {
            self.slow += 1;
            out.push(Self::note(format!(
                "{id}: slow path, deps {} (the answers differ)",
                set(&deps)
            )));
            self.send_all(
                now,
                Msg::Accept {
                    b: 0,
                    id,
                    cmd,
                    deps,
                },
                out,
            );
        }
    }

    /// Lines 26-33. A shop that has committed the command answers yes and
    /// keeps its commit: any accept for it carries the same command and
    /// dependencies (the paper's Invariant 1).
    #[allow(clippy::too_many_arguments)]
    fn accept(
        &mut self,
        now: Millis,
        from: &str,
        b: Ballot,
        id: Id,
        cmd: Cmd,
        deps: BTreeSet<Id>,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let x = self.inst.entry(id.clone()).or_default();
        if x.bal > b {
            return;
        }
        if x.phase != Phase::Committed {
            x.bal = b;
            x.abal = b;
            x.cmd = Some(cmd);
            x.dep = deps;
            x.phase = Phase::Accepted;
            self.persist(&id, out);
            self.wait_more(now, &id);
        }
        self.send(now, from, Msg::AcceptOk { b, id }, out);
    }

    /// Lines 34-36: n - f AcceptOKs, then commit.
    fn accept_ok(
        &mut self,
        now: Millis,
        from: &str,
        b: Ballot,
        id: Id,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let Some(x) = self.inst.get(&id).cloned() else {
            return;
        };
        if x.bal != b || x.phase != Phase::Accepted {
            return;
        }
        let (at, got) =
            self.acc.entry(id.clone()).or_insert((b, BTreeSet::new()));
        if *at != b {
            *at = b;
            got.clear();
        }
        got.insert(from.to_string());
        if got.len() < self.n() - self.f {
            return;
        }
        self.acc.remove(&id);
        let Some(cmd) = x.cmd else { return };
        self.send_all(
            now,
            Msg::Commit {
                b,
                id,
                cmd,
                deps: x.dep,
            },
            out,
        );
    }

    /// Lines 37-42, from any ballot: a committed command's command and
    /// dependencies are the same at every ballot (Invariant 1).
    fn commit(
        &mut self,
        now: Millis,
        id: Id,
        cmd: Cmd,
        deps: BTreeSet<Id>,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let x = self.inst.entry(id.clone()).or_default();
        if x.phase == Phase::Committed {
            return;
        }
        x.cmd = Some(cmd.clone());
        x.dep = deps.clone();
        x.phase = Phase::Committed;
        self.persist(&id, out);
        self.due.remove(&id);
        self.rec.remove(&id);
        self.pre.remove(&id);
        self.acc.remove(&id);
        // a dependency this shop has never seen: wait for it, then recover it
        for d in deps {
            let open = self
                .inst
                .get(&d)
                .is_none_or(|y| y.phase != Phase::Committed);
            if open && !self.due.contains_key(&d) {
                self.inst.entry(d.clone()).or_default();
                self.wait_more(now, &d);
            }
        }
        if cmd == Cmd::Nop
            && let Some((client, rid, since)) = self.waiting.remove(&id)
        {
            out.push(Self::note(format!("{id} ended as Nop")));
            self.answer(now, client, rid, since, kv::unavailable(rid), out);
        }
        self.execute(now, out);
        self.recheck(now, out);
    }

    fn answer(
        &mut self,
        now: Millis,
        client: NodeId,
        rid: i64,
        since: Millis,
        reply: Kv,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let waited = now.saturating_sub(since);
        out.push(Self::note(format!(
            "answers {client}'s request {rid} after {waited} ms"
        )));
        out.push(Effect::Send {
            to: client,
            msg: Msg::Kv(reply),
        });
    }

    /// Figure 1: execute what can be executed. G is every committed
    /// command not yet executed whose dependencies are executed or in G;
    /// its strongly connected components go dependencies first, each in
    /// name order.
    fn execute(&mut self, now: Millis, out: &mut Vec<Effect<Msg>>) {
        let mut g: BTreeSet<Id> = self
            .inst
            .iter()
            .filter(|(i, x)| {
                x.phase == Phase::Committed && !self.executed.contains(*i)
            })
            .map(|(i, _)| i.clone())
            .collect();
        loop {
            let out_of_g: Vec<Id> =
                g.iter()
                    .filter(|i| {
                        self.inst[*i].dep.iter().any(|d| {
                            !self.executed.contains(d) && !g.contains(d)
                        })
                    })
                    .cloned()
                    .collect();
            if out_of_g.is_empty() {
                break;
            }
            for i in out_of_g {
                g.remove(&i);
            }
        }
        if g.is_empty() {
            return;
        }
        let parts = components(&g, |i| {
            self.inst[i]
                .dep
                .iter()
                .filter(|d| g.contains(*d))
                .cloned()
                .collect()
        });
        for part in parts {
            if part.len() > 1 {
                let names: BTreeSet<Id> = part.iter().cloned().collect();
                out.push(Self::note(format!(
                    "{} depend on each other: executed in name order",
                    set(&names)
                )));
            }
            for id in part {
                self.executed.insert(id.clone());
                let Some(Cmd::Kv(req)) = self.inst[&id].cmd.clone() else {
                    continue;
                };
                let reply = kv::apply(&mut self.store, &req);
                self.order.push((id.clone(), now));
                out.push(Self::note(format!("executes {id}: {req}")));
                if let Some(reply) = reply
                    && let Some((client, rid, since)) = self.waiting.remove(&id)
                {
                    self.answer(now, client, rid, since, reply, out);
                }
            }
        }
    }

    /// The shop looks for commands that have waited too long.
    fn tick(&mut self, now: Millis, out: &mut Vec<Effect<Msg>>) {
        let late: Vec<Id> = self
            .due
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(i, _)| i.clone())
            .collect();
        for id in late {
            if self
                .inst
                .get(&id)
                .is_some_and(|x| x.phase == Phase::Committed)
            {
                self.due.remove(&id);
                continue;
            }
            self.wait_more(now, &id);
            self.recover(now, id, out);
        }
    }

    /// Lines 43-45.
    fn recover(&mut self, now: Millis, id: Id, out: &mut Vec<Effect<Msg>>) {
        let bal = self.inst.get(&id).map_or(0, |x| x.bal);
        let b = self.my_ballot(bal);
        out.push(Self::note(format!(
            "{id}: not committed in time; recovers it at ballot {b}"
        )));
        self.rec.insert(
            id.clone(),
            Recovery {
                b,
                q: Vec::new(),
                oks: BTreeMap::new(),
                stage: Stage::Gather,
            },
        );
        self.send_all(now, Msg::Recover { b, id }, out);
    }

    /// Lines 46-49: join the higher ballot and say what this shop holds.
    fn recover_asked(
        &mut self,
        now: Millis,
        from: &str,
        b: Ballot,
        id: Id,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let x = self.inst.entry(id.clone()).or_default();
        if x.bal >= b {
            return;
        }
        x.bal = b;
        let x = x.clone();
        self.persist(&id, out);
        if x.phase != Phase::Committed {
            self.wait_more(now, &id);
        }
        let ok = Msg::RecoverOk {
            b,
            id,
            abal: x.abal,
            cmd: x.cmd,
            deps: x.dep,
            init_deps: x.init_dep,
            phase: x.phase,
        };
        self.send(now, from, ok, out);
    }

    fn recover_ok(
        &mut self,
        now: Millis,
        from: &str,
        b: Ballot,
        id: Id,
        ok: RecOk,
        out: &mut Vec<Effect<Msg>>,
    ) {
        if self.inst.get(&id).map(|x| x.bal) != Some(b) {
            return;
        }
        let quorum = self.n() - self.f;
        let Some(r) = self.rec.get_mut(&id) else {
            return;
        };
        if r.b != b {
            return;
        }
        let gathering = matches!(r.stage, Stage::Gather);
        let late = matches!(r.stage, Stage::Wait { .. })
            && !r.q.iter().any(|q| q == from);
        if gathering {
            r.oks.insert(from.to_string(), ok);
            if r.oks.len() >= quorum {
                r.q = r.oks.keys().cloned().collect();
                self.decide(now, id, out);
            }
            return;
        }
        if !late {
            return;
        }
        // line 76: a late answer that settles it
        match (ok.phase, ok.cmd) {
            (Phase::Committed, Some(cmd)) => {
                self.end(now, b, id, cmd, ok.deps, true, out)
            }
            (Phase::Accepted, Some(cmd)) => {
                self.end(now, b, id, cmd, ok.deps, false, out)
            }
            _ if from == id.by => {
                self.end(now, b, id, Cmd::Nop, BTreeSet::new(), false, out)
            }
            _ => {}
        }
    }

    /// A recovery ends with a commit or an accept at its ballot.
    #[allow(clippy::too_many_arguments)]
    fn end(
        &mut self,
        now: Millis,
        b: Ballot,
        id: Id,
        cmd: Cmd,
        deps: BTreeSet<Id>,
        committed: bool,
        out: &mut Vec<Effect<Msg>>,
    ) {
        self.rec.remove(&id);
        let msg = match committed {
            true => Msg::Commit { b, id, cmd, deps },
            false => Msg::Accept { b, id, cmd, deps },
        };
        self.send_all(now, msg, out);
    }

    /// Lines 52-80: what the first n - f answers allow.
    fn decide(&mut self, now: Millis, id: Id, out: &mut Vec<Effect<Msg>>) {
        let Some(r) = self.rec.get(&id).cloned() else {
            return;
        };
        let b = r.b;
        let oks: Vec<&RecOk> = r.oks.values().collect();
        // lines 54-55 (a commit anywhere in Q is the commit)
        if let Some(ok) = oks.iter().find(|o| o.phase == Phase::Committed)
            && let Some(cmd) = ok.cmd.clone()
        {
            out.push(Self::note(format!("{id}: a shop has it committed")));
            return self.end(now, b, id, cmd, ok.deps.clone(), true, out);
        }
        let top = oks.iter().map(|o| o.abal).max().unwrap_or(0);
        if let Some(ok) = oks
            .iter()
            .find(|o| o.abal == top && o.phase == Phase::Accepted)
            && let Some(cmd) = ok.cmd.clone()
        {
            out.push(Self::note(format!(
                "{id}: accepted at ballot {top}; accepts it again"
            )));
            return self.end(now, b, id, cmd, ok.deps.clone(), false, out);
        }
        // line 56: its command leader answered, so it took no fast path
        if r.q.contains(&id.by) {
            out.push(Self::note(format!(
                "{id}: {} answered, so it took no fast path: Nop",
                id.by
            )));
            return self.end(now, b, id, Cmd::Nop, BTreeSet::new(), false, out);
        }
        // line 57: shops that pre-accepted it with the first dependencies
        let r_set: Vec<(&NodeId, &RecOk)> = r
            .oks
            .iter()
            .filter(|(_, o)| {
                o.phase == Phase::PreAccepted
                    && o.deps == o.init_deps
                    && matches!(o.cmd, Some(Cmd::Kv(_)))
            })
            .collect();
        if r_set.is_empty() || r_set.len() + self.e < r.q.len() {
            out.push(Self::note(format!(
                "{id}: too few shops pre-accepted it unchanged \
                 for a fast path: Nop"
            )));
            return self.end(now, b, id, Cmd::Nop, BTreeSet::new(), false, out);
        }
        let (_, first) = r_set[0];
        let (Some(Cmd::Kv(c)), d) = (first.cmd.clone(), first.deps.clone())
        else {
            return;
        };
        out.push(Self::note(format!(
            "{id}: {} of {} pre-accepted it unchanged, so it may have taken \
             the fast path; validates deps {}",
            r_set.len(),
            r.q.len(),
            set(&d)
        )));
        let r_max = r_set.len();
        if let Some(r) = self.rec.get_mut(&id) {
            r.stage = Stage::Validate {
                c: c.clone(),
                d: d.clone(),
                r_max,
                oks: BTreeMap::new(),
            };
        }
        for q in r.q {
            let msg = Msg::Validate {
                b,
                id: id.clone(),
                cmd: c.clone(),
                deps: d.clone(),
            };
            self.send(now, &q, msg, out);
        }
    }

    /// Lines 81-87: keep the command, and say which commands held here
    /// would stand against it with these dependencies.
    #[allow(clippy::too_many_arguments)]
    fn validate(
        &mut self,
        now: Millis,
        from: &str,
        b: Ballot,
        id: Id,
        c: Kv,
        d: BTreeSet<Id>,
        out: &mut Vec<Effect<Msg>>,
    ) {
        if self.inst.get(&id).map(|x| x.bal) != Some(b) {
            return;
        }
        if let Some(x) = self.inst.get_mut(&id) {
            x.cmd = Some(Cmd::Kv(c.clone()));
            x.init_cmd = Some(c.clone());
            x.init_dep = d.clone();
        }
        self.persist(&id, out);
        let mut against = Vec::new();
        for (j, y) in &self.inst {
            if *j == id || d.contains(j) {
                continue;
            }
            let stands = match y.phase {
                Phase::Committed => match &y.cmd {
                    Some(Cmd::Kv(k)) => {
                        super::conflict(k, &c) && !y.dep.contains(&id)
                    }
                    _ => false,
                },
                _ => match &y.init_cmd {
                    Some(k) => {
                        super::conflict(k, &c) && !y.init_dep.contains(&id)
                    }
                    None => false,
                },
            };
            if stands {
                against.push((j.clone(), y.phase));
            }
        }
        self.send(now, from, Msg::ValidateOk { b, id, against }, out);
    }

    /// Lines 61-69.
    fn validate_ok(
        &mut self,
        now: Millis,
        from: &str,
        b: Ballot,
        id: Id,
        against: Vec<(Id, Phase)>,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let e = self.e;
        let Some(r) = self.rec.get_mut(&id) else {
            return;
        };
        if r.b != b || !r.q.iter().any(|q| q == from) {
            return;
        }
        let Stage::Validate { c, d, r_max, oks } = &mut r.stage else {
            return;
        };
        oks.insert(from.to_string(), against);
        if oks.len() < r.q.len() {
            return;
        }
        let (c, d, r_max) = (c.clone(), d.clone(), *r_max);
        let all: Vec<(Id, Phase)> = oks.values().flatten().cloned().collect();
        let q = r.q.clone();
        if all.is_empty() {
            out.push(Self::note(format!(
                "{id}: nothing stands against it; accepts it with deps {}",
                set(&d)
            )));
            return self.end(now, b, id, Cmd::Kv(c), d, false, out);
        }
        let committed = all.iter().find(|(_, p)| *p == Phase::Committed);
        let outside = all.iter().find(|(j, _)| !q.contains(&j.by));
        if let Some((j, _)) = committed {
            out.push(Self::note(format!(
                "{id}: {j} is committed without it, so {id} took no fast \
                 path: Nop"
            )));
            return self.end(now, b, id, Cmd::Nop, BTreeSet::new(), false, out);
        }
        if r_max + e == q.len()
            && let Some((j, _)) = outside
        {
            out.push(Self::note(format!(
                "{id}: {j} stands against it and its leader {} did not \
                 answer: Nop",
                j.by
            )));
            return self.end(now, b, id, Cmd::Nop, BTreeSet::new(), false, out);
        }
        let names: BTreeSet<Id> = all.into_iter().map(|(j, _)| j).collect();
        out.push(Self::note(format!(
            "{id}: waits for {} to commit",
            set(&names)
        )));
        for j in &names {
            if !self.inst.contains_key(j) {
                self.inst.insert(j.clone(), Inst::default());
                self.wait_more(now, j);
            }
        }
        if let Some(r) = self.rec.get_mut(&id) {
            r.stage = Stage::Wait {
                c,
                d,
                against: names,
            };
        }
        self.send_all(
            now,
            Msg::Waiting {
                id,
                k: r_max as u64,
            },
            out,
        );
    }

    /// Lines 69-75: every recovery that waits, looked at again.
    fn recheck(&mut self, now: Millis, out: &mut Vec<Effect<Msg>>) {
        let limit = (self.n() - self.f - self.e) as u64;
        // (id, ballot, command, deps, the commands against it)
        type Waiting = (Id, Ballot, Kv, BTreeSet<Id>, BTreeSet<Id>);
        let waits: Vec<Waiting> = self
            .rec
            .iter()
            .filter_map(|(id, r)| match &r.stage {
                Stage::Wait { c, d, against } => Some((
                    id.clone(),
                    r.b,
                    c.clone(),
                    d.clone(),
                    against.clone(),
                )),
                _ => None,
            })
            .collect();
        for (id, b, c, d, against) in waits {
            let held = |j: &Id| self.inst.get(j).cloned().unwrap_or_default();
            let without = against
                .iter()
                .find(|j| {
                    let y = held(j);
                    y.phase == Phase::Committed
                        && matches!(y.cmd, Some(Cmd::Kv(_)))
                        && !y.dep.contains(&id)
                })
                .cloned();
            let fine = against.iter().all(|j| {
                let y = held(j);
                y.phase == Phase::Committed
                    && (y.cmd == Some(Cmd::Nop) || y.dep.contains(&id))
            });
            let blocked = against
                .iter()
                .find(|j| self.heard.get(*j).is_some_and(|k| *k > limit))
                .cloned();
            let nop = BTreeSet::new();
            if let Some(j) = without {
                out.push(Self::note(format!(
                    "{id}: {j} committed without it: Nop"
                )));
                self.end(now, b, id, Cmd::Nop, nop, false, out);
            } else if fine {
                out.push(Self::note(format!(
                    "{id}: all committed with it or as Nop; accepts it \
                     with deps {}",
                    set(&d)
                )));
                self.end(now, b, id, Cmd::Kv(c), d, false, out);
            } else if let Some(j) = blocked {
                out.push(Self::note(format!(
                    "{id}: {j}'s recovery waits too: Nop"
                )));
                self.end(now, b, id, Cmd::Nop, nop, false, out);
            }
        }
    }
}

/// Tarjan's strongly connected components of `nodes`, an edge from a
/// command to each command it depends on. Each component comes after
/// every component it depends on, its commands in name order.
pub fn components(
    nodes: &BTreeSet<Id>,
    edges: impl Fn(&Id) -> Vec<Id>,
) -> Vec<Vec<Id>> {
    struct T<'a, F> {
        edges: &'a F,
        index: BTreeMap<Id, usize>,
        low: BTreeMap<Id, usize>,
        stack: Vec<Id>,
        on: BTreeSet<Id>,
        out: Vec<Vec<Id>>,
    }
    fn visit<F: Fn(&Id) -> Vec<Id>>(t: &mut T<F>, v: &Id) {
        let i = t.index.len();
        t.index.insert(v.clone(), i);
        t.low.insert(v.clone(), i);
        t.stack.push(v.clone());
        t.on.insert(v.clone());
        for w in (t.edges)(v) {
            if !t.index.contains_key(&w) {
                visit(t, &w);
                let lw = t.low[&w];
                let lv = t.low.get_mut(v).expect("visited");
                *lv = (*lv).min(lw);
            } else if t.on.contains(&w) {
                let iw = t.index[&w];
                let lv = t.low.get_mut(v).expect("visited");
                *lv = (*lv).min(iw);
            }
        }
        if t.low[v] == t.index[v] {
            let mut part = Vec::new();
            while let Some(w) = t.stack.pop() {
                t.on.remove(&w);
                let done = w == *v;
                part.push(w);
                if done {
                    break;
                }
            }
            part.sort();
            t.out.push(part);
        }
    }
    let mut t = T {
        edges: &edges,
        index: BTreeMap::new(),
        low: BTreeMap::new(),
        stack: Vec::new(),
        on: BTreeSet::new(),
        out: Vec::new(),
    };
    for v in nodes {
        if !t.index.contains_key(v) {
            visit(&mut t, v);
        }
    }
    t.out
}

impl Node for EPaxos {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        match input {
            Input::Start => {
                self.epoch += 1;
                let open: Vec<Id> = self
                    .inst
                    .iter()
                    .filter(|(_, x)| x.phase != Phase::Committed)
                    .map(|(i, _)| i.clone())
                    .collect();
                for id in open {
                    self.wait_more(now, &id);
                }
                self.execute(now, &mut out);
                out.push(Effect::SetTimer {
                    id: self.epoch,
                    after: self.timing.tick,
                });
            }
            Input::Timer(t) if t == self.epoch => {
                self.tick(now, &mut out);
                out.push(Effect::SetTimer {
                    id: self.epoch,
                    after: self.timing.tick,
                });
            }
            Input::Timer(_) => {}
            Input::Message { from, msg } => {
                self.receive(now, &from, msg, &mut out)
            }
        }
        out
    }

    fn status(&self) -> String {
        let committed = self
            .inst
            .values()
            .filter(|x| x.phase == Phase::Committed)
            .count();
        let store: Vec<String> = self
            .store
            .iter()
            .map(|(k, v)| format!("key {k} = {v}"))
            .collect();
        format!(
            "{committed} committed, {} executed; store {}",
            self.order.len(),
            if store.is_empty() {
                "empty".to_string()
            } else {
                store.join(", ")
            }
        )
    }

    /// The disk holds one record each time a command changes here; the
    /// last record of each command is what the shop held. What it had
    /// executed it executes again, in the same order.
    fn restart(&mut self, disk: &str) -> Result<(), String> {
        let mut inst = BTreeMap::new();
        for (k, line) in disk.lines().enumerate() {
            let (id, x) = from_record(line)
                .map_err(|e| format!("record {}: {e}", k + 1))?;
            inst.insert(id, x);
        }
        self.next = inst
            .keys()
            .filter(|i| i.by == self.me)
            .map(|i| i.n)
            .max()
            .unwrap_or(0);
        self.inst = inst;
        self.pre.clear();
        self.acc.clear();
        self.rec.clear();
        self.heard.clear();
        self.due.clear();
        self.store.clear();
        self.executed.clear();
        self.order.clear();
        self.waiting.clear();
        Ok(())
    }
}

fn cmd_json(c: &Cmd) -> Json {
    match c {
        Cmd::Nop => Json::str("nop"),
        Cmd::Kv(k) => k.to_json(),
    }
}

fn cmd_from(v: &Json) -> Result<Cmd, String> {
    match v.as_str() {
        Some("nop") => Ok(Cmd::Nop),
        _ => Ok(Cmd::Kv(Kv::from_json(v)?)),
    }
}

fn get<'a>(body: &'a Json, k: &str) -> Result<&'a Json, String> {
    body.get(k).ok_or_else(|| format!("no {k:?}"))
}

fn ballot(body: &Json, k: &str) -> Result<Ballot, String> {
    let n = int(body, k)?;
    u64::try_from(n).map_err(|_| format!("{k:?}: {n} is below 0"))
}

/// One disk record: a command as this shop holds it.
fn record(id: &Id, x: &Inst) -> Json {
    let opt = |o: Option<Json>| o.unwrap_or(Json::Null);
    Json::obj(vec![
        ("id", Json::str(&id.to_string())),
        ("bal", Json::Int(x.bal as i64)),
        ("abal", Json::Int(x.abal as i64)),
        ("phase", Json::str(x.phase.name())),
        ("cmd", opt(x.cmd.as_ref().map(cmd_json))),
        ("dep", ids_json(&x.dep)),
        ("init_cmd", opt(x.init_cmd.as_ref().map(|k| k.to_json()))),
        ("init_dep", ids_json(&x.init_dep)),
    ])
}

fn from_record(line: &str) -> Result<(Id, Inst), String> {
    let j = Json::parse(line)?;
    let id = id_from(&j, "id")?;
    let phase = j.get("phase").and_then(Json::as_str).ok_or("no phase")?;
    let cmd = match get(&j, "cmd")? {
        Json::Null => None,
        v => Some(cmd_from(v)?),
    };
    let init_cmd = match get(&j, "init_cmd")? {
        Json::Null => None,
        v => Some(Kv::from_json(v)?),
    };
    Ok((
        id,
        Inst {
            bal: ballot(&j, "bal")?,
            abal: ballot(&j, "abal")?,
            phase: Phase::parse(phase)?,
            cmd,
            dep: ids_from(&j, "dep")?,
            init_cmd,
            init_dep: ids_from(&j, "init_dep")?,
        },
    ))
}

impl Wire for Msg {
    fn from_json(body: &Json) -> Result<Msg, String> {
        let id = || id_from(body, "id");
        let b = || ballot(body, "ballot");
        let deps = || ids_from(body, "deps");
        let req = || Kv::from_json(get(body, "cmd")?);
        let msg = match kind(body)? {
            "pre_accept" => Msg::PreAccept {
                id: id()?,
                cmd: req()?,
                deps: deps()?,
            },
            "pre_accept_ok" => Msg::PreAcceptOk {
                id: id()?,
                deps: deps()?,
            },
            "accept" => Msg::Accept {
                b: b()?,
                id: id()?,
                cmd: cmd_from(get(body, "cmd")?)?,
                deps: deps()?,
            },
            "accept_ok" => Msg::AcceptOk { b: b()?, id: id()? },
            "commit" => Msg::Commit {
                b: b()?,
                id: id()?,
                cmd: cmd_from(get(body, "cmd")?)?,
                deps: deps()?,
            },
            "recover" => Msg::Recover { b: b()?, id: id()? },
            "recover_ok" => Msg::RecoverOk {
                b: b()?,
                id: id()?,
                abal: ballot(body, "abal")?,
                cmd: match get(body, "cmd")? {
                    Json::Null => None,
                    v => Some(cmd_from(v)?),
                },
                deps: deps()?,
                init_deps: ids_from(body, "init_deps")?,
                phase: Phase::parse(
                    body.get("phase")
                        .and_then(Json::as_str)
                        .ok_or("no phase")?,
                )?,
            },
            "validate" => Msg::Validate {
                b: b()?,
                id: id()?,
                cmd: req()?,
                deps: deps()?,
            },
            "validate_ok" => {
                let list = get(body, "against")?.as_arr().ok_or("no list")?;
                let mut against = Vec::new();
                for pair in list {
                    let p = pair.as_arr().ok_or("not a pair")?;
                    let [i, ph] = p else {
                        return Err("not a pair".into());
                    };
                    let i = Id::parse(i.as_str().ok_or("not a name")?)?;
                    let ph = Phase::parse(ph.as_str().ok_or("not a phase")?)?;
                    against.push((i, ph));
                }
                Msg::ValidateOk {
                    b: b()?,
                    id: id()?,
                    against,
                }
            }
            "waiting" => Msg::Waiting {
                id: id()?,
                k: ballot(body, "k")?,
            },
            _ => Msg::Kv(Kv::from_json(body)?),
        };
        Ok(msg)
    }

    fn to_json(&self) -> Json {
        let s = |id: &Id| Json::str(&id.to_string());
        let n = |v: &u64| Json::Int(*v as i64);
        let pairs = match self {
            Msg::Kv(k) => return k.to_json(),
            Msg::PreAccept { id, cmd, deps } => vec![
                ("type", Json::str("pre_accept")),
                ("id", s(id)),
                ("cmd", cmd.to_json()),
                ("deps", ids_json(deps)),
            ],
            Msg::PreAcceptOk { id, deps } => vec![
                ("type", Json::str("pre_accept_ok")),
                ("id", s(id)),
                ("deps", ids_json(deps)),
            ],
            Msg::Accept { b, id, cmd, deps }
            | Msg::Commit { b, id, cmd, deps } => {
                let t = match self {
                    Msg::Accept { .. } => "accept",
                    _ => "commit",
                };
                vec![
                    ("type", Json::str(t)),
                    ("ballot", n(b)),
                    ("id", s(id)),
                    ("cmd", cmd_json(cmd)),
                    ("deps", ids_json(deps)),
                ]
            }
            Msg::AcceptOk { b, id } | Msg::Recover { b, id } => {
                let t = match self {
                    Msg::AcceptOk { .. } => "accept_ok",
                    _ => "recover",
                };
                vec![("type", Json::str(t)), ("ballot", n(b)), ("id", s(id))]
            }
            Msg::RecoverOk {
                b,
                id,
                abal,
                cmd,
                deps,
                init_deps,
                phase,
            } => vec![
                ("type", Json::str("recover_ok")),
                ("ballot", n(b)),
                ("id", s(id)),
                ("abal", n(abal)),
                ("cmd", cmd.as_ref().map_or(Json::Null, cmd_json)),
                ("deps", ids_json(deps)),
                ("init_deps", ids_json(init_deps)),
                ("phase", Json::str(phase.name())),
            ],
            Msg::Validate { b, id, cmd, deps } => vec![
                ("type", Json::str("validate")),
                ("ballot", n(b)),
                ("id", s(id)),
                ("cmd", cmd.to_json()),
                ("deps", ids_json(deps)),
            ],
            Msg::ValidateOk { b, id, against } => vec![
                ("type", Json::str("validate_ok")),
                ("ballot", n(b)),
                ("id", s(id)),
                (
                    "against",
                    Json::Arr(
                        against
                            .iter()
                            .map(|(i, p)| {
                                Json::Arr(vec![s(i), Json::str(p.name())])
                            })
                            .collect(),
                    ),
                ),
            ],
            Msg::Waiting { id, k } => {
                vec![("type", Json::str("waiting")), ("id", s(id)), ("k", n(k))]
            }
        };
        Json::obj(pairs)
    }
}

/// The key a command touches, for the hunt's checks.
pub fn key_of(x: &Inst) -> Option<i64> {
    match &x.cmd {
        Some(Cmd::Kv(k)) => key(k),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Faults, Sim};

    fn five(delay: Millis) -> Sim<EPaxos> {
        let mut sim = Sim::new("swaledale", Faults::none(delay));
        let all = super::super::shops();
        for s in super::super::SHOPS {
            let rng = Stream::new("swaledale", &format!("recover/{s}"));
            sim.add(s, EPaxos::new(s, &all, Timing::NEAR, rng));
        }
        sim.hide_timers();
        sim
    }

    fn write(id: i64, key: i64) -> Msg {
        Msg::Kv(Kv::Write { id, key, value: id })
    }

    fn has(sim: &Sim<EPaxos>, want: &str) -> bool {
        sim.trace.iter().any(|l| l.contains(want))
    }

    #[test]
    fn five_shops_tolerate_two_crashes_and_three_answers_go_fast() {
        assert_eq!(tolerates(5), (2, 2));
        assert_eq!(tolerates(3), (1, 1));
        assert_eq!(tolerates(7), (3, 2));
    }

    #[test]
    fn no_conflict_takes_the_fast_path_in_one_round_trip() {
        let mut sim = five(60);
        sim.customer(0, "ruth", write(1, 1));
        sim.run(1_000);
        assert!(has(&sim, "ruth.1: fast path, 3 of 5 agree on deps {}"));
        assert!(has(&sim, "answers customer's request 1 after 120 ms"));
        for (_, n) in sim.nodes() {
            assert_eq!(n.store().get(&1), Some(&1));
        }
    }

    #[test]
    fn a_conflict_takes_the_slow_path_and_one_order() {
        let mut sim = five(60);
        sim.customer(0, "ruth", write(1, 0));
        sim.customer(0, "tom", write(1, 0));
        sim.run(2_000);
        assert!(has(&sim, "slow path"));
        let orders: Vec<Vec<Id>> = sim
            .nodes()
            .map(|(_, n)| n.order().iter().map(|(i, _)| i.clone()).collect())
            .collect();
        assert_eq!(orders[0].len(), 2);
        assert!(orders.iter().all(|o| *o == orders[0]));
    }

    #[test]
    fn components_come_dependencies_first() {
        // the paper's Figure 2: c1 -> c4, c1 -> c2 <-> c3 (c -> c' means
        // c is a dependency of c')
        let c = |n| Id::new("c", n);
        let deps: BTreeMap<Id, Vec<Id>> = [
            (c(1), vec![]),
            (c(2), vec![c(1), c(3)]),
            (c(3), vec![c(2)]),
            (c(4), vec![c(1)]),
        ]
        .into_iter()
        .collect();
        let nodes: BTreeSet<Id> = deps.keys().cloned().collect();
        let parts = components(&nodes, |i| deps[i].clone());
        assert_eq!(parts, vec![vec![c(1)], vec![c(2), c(3)], vec![c(4)]]);
    }

    #[test]
    fn a_crashed_leader_s_command_is_recovered() {
        let mut sim = five(60);
        sim.customer(0, "tom", write(1, 2));
        // tom's PreAccepts are out; tom stops before any answer is back
        sim.crash_at(100, "tom");
        sim.run(3_000);
        for s in ["ruth", "alan", "jess", "depot"] {
            let n = sim.node(s).unwrap();
            let x = &n.commands()[&Id::new("tom", 1)];
            assert_eq!(x.phase, Phase::Committed, "{s}");
        }
        assert!(has(&sim, "recovers it at ballot"));
    }

    #[test]
    fn records_and_messages_round_trip() {
        let id = Id::new("ruth", 3);
        let x = Inst {
            bal: 7,
            abal: 2,
            phase: Phase::Accepted,
            cmd: Some(Cmd::Nop),
            dep: [Id::new("tom", 1)].into_iter().collect(),
            init_cmd: Some(Kv::Read { id: 4, key: 0 }),
            init_dep: BTreeSet::new(),
        };
        assert_eq!(
            from_record(&record(&id, &x).to_string()),
            Ok((id.clone(), x))
        );
        let msgs = [
            Msg::ValidateOk {
                b: 7,
                id: id.clone(),
                against: vec![(Id::new("alan", 2), Phase::Committed)],
            },
            Msg::RecoverOk {
                b: 7,
                id: id.clone(),
                abal: 0,
                cmd: None,
                deps: BTreeSet::new(),
                init_deps: BTreeSet::new(),
                phase: Phase::Initial,
            },
            Msg::Commit {
                b: 0,
                id: id.clone(),
                cmd: Cmd::Kv(Kv::Write {
                    id: 1,
                    key: 0,
                    value: 1,
                }),
                deps: [Id::new("tom", 1)].into_iter().collect(),
            },
            Msg::Waiting { id, k: 2 },
        ];
        for m in msgs {
            assert_eq!(Msg::from_json(&m.to_json()), Ok(m));
        }
    }

    #[test]
    fn a_restarted_shop_executes_the_same_order_again() {
        let mut sim = five(60);
        sim.customer(0, "ruth", write(1, 0));
        sim.customer(0, "tom", write(1, 0));
        sim.customer(300, "alan", write(1, 0));
        sim.run(1_500);
        let before: Vec<Id> = sim
            .node("jess")
            .unwrap()
            .order()
            .iter()
            .map(|(i, _)| i.clone())
            .collect();
        sim.crash_at(1_600, "jess");
        sim.restart_at(1_700, "jess", true);
        sim.run(2_000);
        assert!(!sim.is_down("jess"));
        let after: Vec<Id> = sim
            .node("jess")
            .unwrap()
            .order()
            .iter()
            .map(|(i, _)| i.clone())
            .collect();
        assert_eq!(before.len(), 3);
        assert_eq!(before, after);
    }
}
