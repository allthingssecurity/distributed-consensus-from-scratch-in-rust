//! Chapter 9: an Accord-style protocol (Apache Cassandra's CEP-15, Elliott
//! Smith, Zhang, Eggleston and others), cut down to its normal case.
//!
//! The command leader stamps each command with a timestamp from its
//! hybrid logical clock (chapter 2), its own name breaking ties, and
//! sends it in a PreAccept. A shop that holds no conflicting command
//! with a later timestamp takes the proposed one; otherwise it proposes a
//! later one of its own. Each answer lists the conflicting commands with
//! earlier timestamps (the dependencies). With n shops and f that may
//! crash:
//!
//!   fast path  (n + f + 1) / 2 shops, rounded up, take the leader's
//!              timestamp: commit with it, one round trip.
//!   slow path  a majority has answered and some proposed later: the
//!              latest timestamp proposed, accepted by a majority (whose
//!              answers give the dependencies again), then commit.
//!
//! A shop executes a committed command once every dependency is committed
//! and every dependency with an earlier timestamp is executed: conflicting
//! commands go in timestamp order, the same at every shop. Tempo (Enes et
//! al., EuroSys 2021) calls a command whose earlier commands are all known
//! stable; waiting for the dependencies is how a shop learns that.
//!
//! The reorder buffer (`hold`): a shop may hold a PreAccept until its own
//! clock passes the proposed timestamp plus `hold` ms, so that commands
//! sent at nearly the same time are taken in timestamp order everywhere
//! and keep the fast path, at the price of the wait.
//!
//! Left out on purpose: recovery when a command leader crashes (Accord's
//! is in the CEP and its paper), and resending lost messages. This node is
//! for the simulator's calm network and the world lab's runs; chapter 9's
//! hunt and Maelstrom runs use EPaxos*.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::{Id, id_from, ids_from, ids_json, set};
use crate::clock::{Hlc, HlcStamp};
use crate::json::Json;
use crate::maelstrom::{Wire, kind};
use crate::node::{Effect, Input, Millis, Node, NodeId};
use crate::raft::kv::{self, Kv};

/// A timestamp: a hybrid clock's stamp, then the shop's name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ts {
    pub at: HlcStamp,
    pub by: NodeId,
}

impl fmt::Display for Ts {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "({}, {}, {})", self.at.l, self.at.c, self.by)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    PreAccepted,
    Accepted,
    Committed,
}

/// One command as one shop holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rec {
    pub cmd: Kv,
    pub ts: Ts,
    pub status: Status,
    pub deps: BTreeSet<Id>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Kv(Kv),
    PreAccept {
        id: Id,
        cmd: Kv,
        t0: Ts,
    },
    PreAcceptOk {
        id: Id,
        t: Ts,
        deps: BTreeSet<Id>,
    },
    Accept {
        id: Id,
        cmd: Kv,
        t: Ts,
    },
    AcceptOk {
        id: Id,
        deps: BTreeSet<Id>,
    },
    Commit {
        id: Id,
        cmd: Kv,
        t: Ts,
        deps: BTreeSet<Id>,
    },
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Kv(k) => write!(f, "{k}"),
            Msg::PreAccept { id, cmd, t0 } => {
                write!(f, "PreAccept {id} ({cmd}) at {t0}")
            }
            Msg::PreAcceptOk { id, t, deps } => {
                write!(f, "PreAcceptOK {id} at {t}, deps {}", set(deps))
            }
            Msg::Accept { id, cmd, t } => {
                write!(f, "Accept {id} ({cmd}) at {t}")
            }
            Msg::AcceptOk { id, deps } => {
                write!(f, "AcceptOK {id}, deps {}", set(deps))
            }
            Msg::Commit { id, cmd, t, deps } => {
                write!(f, "Commit {id} ({cmd}) at {t}, deps {}", set(deps))
            }
        }
    }
}

/// For n shops, f that may crash: the fast quorum, (n + f + 1) / 2
/// rounded up, and the majority, f + 1.
pub fn quorums(n: usize) -> (usize, usize) {
    let f = (n - 1) / 2;
    ((n + f + 2) / 2, f + 1)
}

/// One shop running the Accord-style protocol.
pub struct Accord {
    me: NodeId,
    all: Vec<NodeId>,
    fast_q: usize,
    majority: usize,
    hold: Millis,
    hlc: Hlc,
    next: u64,
    recs: BTreeMap<Id, Rec>,
    /// the reorder buffer: (when, arrival) -> the PreAccept and its sender
    held: BTreeMap<(Millis, u64), (NodeId, Msg)>,
    arrived: u64,
    /// command leader: answers so far
    pre: BTreeMap<Id, BTreeMap<NodeId, (Ts, BTreeSet<Id>)>>,
    acc: BTreeMap<Id, BTreeMap<NodeId, BTreeSet<Id>>>,
    store: BTreeMap<i64, i64>,
    executed: BTreeSet<Id>,
    order: Vec<(Id, Millis)>,
    waiting: BTreeMap<Id, (NodeId, i64, Millis)>,
    fast: u64,
    slow: u64,
}

impl Accord {
    pub fn new(me: &str, all: &[NodeId], hold: Millis) -> Accord {
        let mut all = all.to_vec();
        all.sort();
        let (fast_q, majority) = quorums(all.len());
        Accord {
            me: me.to_string(),
            all,
            fast_q,
            majority,
            hold,
            hlc: Hlc::default(),
            next: 0,
            recs: BTreeMap::new(),
            held: BTreeMap::new(),
            arrived: 0,
            pre: BTreeMap::new(),
            acc: BTreeMap::new(),
            store: BTreeMap::new(),
            executed: BTreeSet::new(),
            order: Vec::new(),
            waiting: BTreeMap::new(),
            fast: 0,
            slow: 0,
        }
    }

    pub fn commands(&self) -> &BTreeMap<Id, Rec> {
        &self.recs
    }

    pub fn order(&self) -> &[(Id, Millis)] {
        &self.order
    }

    pub fn store(&self) -> &BTreeMap<i64, i64> {
        &self.store
    }

    pub fn paths(&self) -> (u64, u64) {
        (self.fast, self.slow)
    }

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

    /// The conflicting commands held here (other than `id`), with their
    /// timestamps.
    fn conflicting(&self, id: &Id, req: &Kv) -> Vec<(Id, Ts)> {
        self.recs
            .iter()
            .filter(|(j, r)| *j != id && super::conflict(&r.cmd, req))
            .map(|(j, r)| (j.clone(), r.ts.clone()))
            .collect()
    }

    fn earlier(&self, id: &Id, req: &Kv, t: &Ts) -> BTreeSet<Id> {
        self.conflicting(id, req)
            .into_iter()
            .filter(|(_, ts)| ts < t)
            .map(|(j, _)| j)
            .collect()
    }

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
        let t0 = Ts {
            at: self.hlc.tick(now),
            by: self.me.clone(),
        };
        out.push(Effect::Note(format!("takes {req} as {id} at {t0}")));
        self.waiting
            .insert(id.clone(), (from.to_string(), rid, now));
        self.send_all(now, Msg::PreAccept { id, cmd: req, t0 }, out);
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
            Msg::PreAccept { ref t0, .. } => {
                let until = t0.at.l + self.hold;
                if self.hold > 0 && now < until {
                    self.arrived += 1;
                    self.held
                        .insert((until, self.arrived), (from.to_string(), msg));
                    out.push(Effect::SetTimer {
                        id: self.arrived,
                        after: until - now,
                    });
                } else {
                    self.pre_accept(now, from, msg, out);
                }
            }
            Msg::PreAcceptOk { id, t, deps } => {
                self.pre_accept_ok(now, from, id, t, deps, out)
            }
            Msg::Accept { id, cmd, t } => {
                self.hlc.receive(now, t.at);
                let deps = self.earlier(&id, &cmd, &t);
                let r = self.recs.entry(id.clone()).or_insert(Rec {
                    cmd,
                    ts: t.clone(),
                    status: Status::Accepted,
                    deps: BTreeSet::new(),
                });
                if r.status != Status::Committed {
                    r.ts = t;
                    r.status = Status::Accepted;
                }
                self.send(now, from, Msg::AcceptOk { id, deps }, out);
            }
            Msg::AcceptOk { id, deps } => {
                self.accept_ok(now, from, id, deps, out)
            }
            Msg::Commit { id, cmd, t, deps } => {
                self.hlc.receive(now, t.at);
                let r = self.recs.entry(id.clone()).or_insert(Rec {
                    cmd: cmd.clone(),
                    ts: t.clone(),
                    status: Status::Committed,
                    deps: deps.clone(),
                });
                *r = Rec {
                    cmd,
                    ts: t,
                    status: Status::Committed,
                    deps,
                };
                self.execute(now, out);
            }
        }
    }

    /// A shop's answer to a PreAccept: the proposed timestamp if no
    /// conflicting command here has a later one, else a later one.
    fn pre_accept(
        &mut self,
        now: Millis,
        from: &str,
        msg: Msg,
        out: &mut Vec<Effect<Msg>>,
    ) {
        let Msg::PreAccept { id, cmd, t0 } = msg else {
            return;
        };
        if self.recs.contains_key(&id) {
            return;
        }
        self.hlc.receive(now, t0.at);
        let latest = self
            .conflicting(&id, &cmd)
            .into_iter()
            .map(|(_, ts)| ts)
            .max();
        let t = match latest {
            Some(m) if m > t0 => {
                let at = self.hlc.receive(now, m.at);
                Ts {
                    at,
                    by: self.me.clone(),
                }
            }
            _ => t0,
        };
        let deps = self.earlier(&id, &cmd, &t);
        self.recs.insert(
            id.clone(),
            Rec {
                cmd,
                ts: t.clone(),
                status: Status::PreAccepted,
                deps: BTreeSet::new(),
            },
        );
        self.send(now, from, Msg::PreAcceptOk { id, t, deps }, out);
    }

    fn pre_accept_ok(
        &mut self,
        now: Millis,
        from: &str,
        id: Id,
        t: Ts,
        deps: BTreeSet<Id>,
        out: &mut Vec<Effect<Msg>>,
    ) {
        if id.by != self.me {
            return;
        }
        let Some(r) = self.recs.get(&id).cloned() else {
            return;
        };
        if r.status != Status::PreAccepted {
            return;
        }
        let got = self.pre.entry(id.clone()).or_default();
        got.insert(from.to_string(), (t, deps));
        self.decide(now, id, out);
    }

    /// The command leader's choice of path, once enough have answered.
    fn decide(&mut self, now: Millis, id: Id, out: &mut Vec<Effect<Msg>>) {
        let Some(got) = self.pre.get(&id).cloned() else {
            return;
        };
        let Some(r) = self.recs.get(&id).cloned() else {
            return;
        };
        // the leader's own timestamp: the one it sent
        let Some(t0) = got.get(&self.me).map(|(t, _)| t.clone()) else {
            return;
        };
        let all_t0 = got.values().all(|(t, _)| *t == t0);
        let deps: BTreeSet<Id> =
            got.values().flat_map(|(_, d)| d.iter().cloned()).collect();
        if all_t0 && got.len() >= self.fast_q {
            self.pre.remove(&id);
            self.fast += 1;
            out.push(Effect::Note(format!(
                "{id}: fast path, {} of {} take {t0}, deps {}",
                got.len(),
                self.all.len(),
                set(&deps)
            )));
            let m = Msg::Commit {
                id,
                cmd: r.cmd,
                t: t0,
                deps,
            };
            self.send_all(now, m, out);
        } else if !all_t0 && got.len() >= self.majority {
            self.pre.remove(&id);
            self.slow += 1;
            let t = got.values().map(|(t, _)| t.clone()).max().unwrap_or(t0);
            out.push(Effect::Note(format!(
                "{id}: slow path at {t} (a shop proposed later)"
            )));
            self.send_all(now, Msg::Accept { id, cmd: r.cmd, t }, out);
        }
    }

    fn accept_ok(
        &mut self,
        now: Millis,
        from: &str,
        id: Id,
        deps: BTreeSet<Id>,
        out: &mut Vec<Effect<Msg>>,
    ) {
        if id.by != self.me {
            return;
        }
        let Some(r) = self.recs.get(&id).cloned() else {
            return;
        };
        if r.status != Status::Accepted {
            return;
        }
        let got = self.acc.entry(id.clone()).or_default();
        got.insert(from.to_string(), deps);
        if got.len() < self.majority {
            return;
        }
        let deps: BTreeSet<Id> = got.values().flatten().cloned().collect();
        self.acc.remove(&id);
        let m = Msg::Commit {
            id,
            cmd: r.cmd,
            t: r.ts,
            deps,
        };
        self.send_all(now, m, out);
    }

    /// Execute every committed command whose dependencies are committed
    /// and, where earlier, executed; in timestamp order.
    fn execute(&mut self, now: Millis, out: &mut Vec<Effect<Msg>>) {
        loop {
            let mut ready: Vec<(Ts, Id)> = Vec::new();
            for (id, r) in &self.recs {
                if r.status != Status::Committed || self.executed.contains(id) {
                    continue;
                }
                let ok = r.deps.iter().all(|d| match self.recs.get(d) {
                    Some(x) if x.status == Status::Committed => {
                        x.ts > r.ts || self.executed.contains(d)
                    }
                    _ => false,
                });
                if ok {
                    ready.push((r.ts.clone(), id.clone()));
                }
            }
            if ready.is_empty() {
                return;
            }
            ready.sort();
            // the earliest ready one; then look again
            let (ts, id) = ready.remove(0);
            self.executed.insert(id.clone());
            let req = self.recs[&id].cmd.clone();
            let reply = kv::apply(&mut self.store, &req);
            self.order.push((id.clone(), now));
            out.push(Effect::Note(format!("executes {id} at {ts}: {req}")));
            if let Some(reply) = reply
                && let Some((client, rid, since)) = self.waiting.remove(&id)
            {
                let waited = now.saturating_sub(since);
                out.push(Effect::Note(format!(
                    "answers {client}'s request {rid} after {waited} ms"
                )));
                out.push(Effect::Send {
                    to: client,
                    msg: Msg::Kv(reply),
                });
            }
        }
    }
}

impl Node for Accord {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        match input {
            Input::Start => {}
            Input::Timer(_) => {
                while let Some(e) = self.held.first_entry() {
                    if e.key().0 > now {
                        break;
                    }
                    let (from, msg) = e.remove();
                    self.pre_accept(now, &from, msg, &mut out);
                }
            }
            Input::Message { from, msg } => {
                self.receive(now, &from, msg, &mut out)
            }
        }
        out
    }

    fn status(&self) -> String {
        let committed = self
            .recs
            .values()
            .filter(|r| r.status == Status::Committed)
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
}

fn ts_json(t: &Ts) -> Json {
    Json::Arr(vec![
        Json::Int(t.at.l as i64),
        Json::Int(t.at.c as i64),
        Json::str(&t.by),
    ])
}

fn ts_from(body: &Json, k: &str) -> Result<Ts, String> {
    let bad = || format!("{k:?} is not a timestamp [l, c, shop]");
    let v = body.get(k).and_then(Json::as_arr).ok_or_else(bad)?;
    let [l, c, by] = v else { return Err(bad()) };
    let num = |j: &Json| {
        j.as_i64()
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(bad)
    };
    Ok(Ts {
        at: HlcStamp {
            l: num(l)?,
            c: num(c)?,
        },
        by: by.as_str().ok_or_else(bad)?.to_string(),
    })
}

fn req_from(body: &Json) -> Result<Kv, String> {
    Kv::from_json(body.get("cmd").ok_or("no \"cmd\"")?)
}

impl Wire for Msg {
    fn from_json(body: &Json) -> Result<Msg, String> {
        let id = || id_from(body, "id");
        let msg = match kind(body)? {
            "pre_accept" => Msg::PreAccept {
                id: id()?,
                cmd: req_from(body)?,
                t0: ts_from(body, "t")?,
            },
            "pre_accept_ok" => Msg::PreAcceptOk {
                id: id()?,
                t: ts_from(body, "t")?,
                deps: ids_from(body, "deps")?,
            },
            "accept" => Msg::Accept {
                id: id()?,
                cmd: req_from(body)?,
                t: ts_from(body, "t")?,
            },
            "accept_ok" => Msg::AcceptOk {
                id: id()?,
                deps: ids_from(body, "deps")?,
            },
            "commit" => Msg::Commit {
                id: id()?,
                cmd: req_from(body)?,
                t: ts_from(body, "t")?,
                deps: ids_from(body, "deps")?,
            },
            _ => Msg::Kv(Kv::from_json(body)?),
        };
        Ok(msg)
    }

    fn to_json(&self) -> Json {
        let s = |id: &Id| Json::str(&id.to_string());
        let pairs = match self {
            Msg::Kv(k) => return k.to_json(),
            Msg::PreAccept { id, cmd, t0 } => vec![
                ("type", Json::str("pre_accept")),
                ("id", s(id)),
                ("cmd", cmd.to_json()),
                ("t", ts_json(t0)),
            ],
            Msg::PreAcceptOk { id, t, deps } => vec![
                ("type", Json::str("pre_accept_ok")),
                ("id", s(id)),
                ("t", ts_json(t)),
                ("deps", ids_json(deps)),
            ],
            Msg::Accept { id, cmd, t } => vec![
                ("type", Json::str("accept")),
                ("id", s(id)),
                ("cmd", cmd.to_json()),
                ("t", ts_json(t)),
            ],
            Msg::AcceptOk { id, deps } => vec![
                ("type", Json::str("accept_ok")),
                ("id", s(id)),
                ("deps", ids_json(deps)),
            ],
            Msg::Commit { id, cmd, t, deps } => vec![
                ("type", Json::str("commit")),
                ("id", s(id)),
                ("cmd", cmd.to_json()),
                ("t", ts_json(t)),
                ("deps", ids_json(deps)),
            ],
        };
        Json::obj(pairs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Faults, Sim};

    fn five(delay: Millis, hold: Millis) -> Sim<Accord> {
        let mut sim = Sim::new("swaledale", Faults::none(delay));
        let all = super::super::shops();
        for s in super::super::SHOPS {
            sim.add(s, Accord::new(s, &all, hold));
        }
        sim.hide_timers();
        sim
    }

    fn write(id: i64, key: i64) -> Msg {
        Msg::Kv(Kv::Write { id, key, value: id })
    }

    #[test]
    fn five_shops_need_four_for_the_fast_path() {
        assert_eq!(quorums(5), (4, 3));
        assert_eq!(quorums(3), (3, 2));
    }

    #[test]
    fn no_conflict_is_one_round_trip() {
        let mut sim = five(60, 0);
        sim.customer(0, "ruth", write(1, 1));
        sim.run(1_000);
        let t = &sim.trace;
        assert!(t.iter().any(|l| l.contains("ruth.1: fast path, 4 of 5")));
        assert!(t.iter().any(|l| l.contains("request 1 after 120 ms")));
    }

    #[test]
    fn conflicts_execute_in_timestamp_order_everywhere() {
        let mut sim = five(60, 0);
        for (k, s) in super::super::SHOPS.iter().enumerate() {
            sim.customer(k as u64 * 7, s, write(k as i64 + 1, 0));
        }
        sim.run(3_000);
        let orders: Vec<Vec<Id>> = sim
            .nodes()
            .map(|(_, n)| n.order().iter().map(|(i, _)| i.clone()).collect())
            .collect();
        assert_eq!(orders[0].len(), 5);
        assert!(orders.iter().all(|o| *o == orders[0]));
    }

    #[test]
    fn messages_round_trip() {
        let t = Ts {
            at: HlcStamp { l: 120, c: 2 },
            by: "tom".into(),
        };
        let m = Msg::Commit {
            id: Id::new("tom", 1),
            cmd: Kv::Read { id: 3, key: 0 },
            t,
            deps: [Id::new("ruth", 2)].into_iter().collect(),
        };
        assert_eq!(Msg::from_json(&m.to_json()), Ok(m));
    }
}
