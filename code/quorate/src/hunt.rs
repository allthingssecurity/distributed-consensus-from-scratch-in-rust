//! Chapter 8: the hunt. Run the Raft store of chapters 4 to 7 under a
//! fault schedule drawn from a seed, check the protocol's rules after
//! every event, and keep the seeds that break one.
//!
//!   quorate hunt --seeds 1..2000          every seed from 1 to 2000
//!   quorate hunt --seed 417               one seed: its schedule, what it
//!                                         broke, and the schedule shrunk
//!   quorate hunt --seed 417 --keep 2,5 --trace 6000..6600
//!                                         replay only faults 2 and 5, with
//!                                         the trace from t=6.000 to t=6.600
//!   quorate hunt ... --plant vote-twice   a shop votes twice in a term
//!   quorate hunt ... --plant prevote-gap  chapter 7's PreVote, put back
//!   quorate hunt --protocol epaxos ...    chapter 9: five shops on
//!                                         EPaxos* (leaderless/hunt.rs)
//!   quorate hunt --protocol pbft ...      chapter 10: four shops on PBFT,
//!                                         one of them lying (bft/hunt.rs)
//!
//! A run is three shops (ruth, tom, alan) with PreVote and CheckQuorum on,
//! as `quorate raft` runs them, and ReadIndex reads. For its first 6
//! seconds the seed's faults happen: lost, copied and slow messages, crashes
//! and restarts (with the disk), shops cut off, one-way cuts, clocks that
//! gain or lose. Then the network is calm and every crashed shop starts
//! again, except at most one, which a schedule may take down for good.
//! Customers write, read and compare-and-set two keys throughout.
//!
//! The rules, checked after every event (Ongaro and Ousterhout, 2014,
//! Figure 3):
//!   election safety      at most one leader in a term
//!   log matching         two ledgers with a line of the same number and
//!                        term agree on every line up to it
//!   leader completeness  a line committed in a term is in the ledger of
//!                        every leader of a later term
//!   state machine safety no two shops commit different lines at one number
//! and, at the end of the run, chapter 7's checker on what the customers
//! were told (linearizability). One rule more is about liveness: within 3
//! seconds of the faults stopping, the running shops have a leader they
//! all follow (a majority is running and nothing is lost).

use std::collections::BTreeMap;
use std::fmt;

use crate::clock::TillClock;
use crate::linearize;
use crate::node::{Effect, Input, Millis, Node, NodeId};
use crate::raft::kv::Kv;
use crate::raft::node::{Liveness, Raft, Reads, Role, Timing};
use crate::raft::{Entry, Msg, Term};
use crate::rng::Stream;
use crate::sim::{Cut, Faults, OneWay, Sim, secs};

/// The shops, in the book's order.
pub const SHOPS: [&str; 3] = ["ruth", "tom", "alan"];
/// The faults happen before this time ...
pub const FAULTS_END: Millis = 6_000;
/// ... and a leader every running shop follows must be there this long
/// after it.
pub const BOUND: Millis = 3_000;
/// The run ends here.
pub const UNTIL: Millis = 10_000;
/// The calm network's delay, before any fault and after them all.
pub const CALM: (Millis, Millis) = (2, 12);
/// The customers' requests in a run.
pub const REQUESTS: i64 = 80;
/// The search's patience on one key's history (chapter 7's checker).
const MOST: u64 = 100_000_000;

/// One fault of a schedule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// this percent of messages lost, until the faults stop
    Lose(u64),
    /// this percent of messages arriving twice
    Duplicate(u64),
    /// each message takes from .0 to .1 ms (instead of `CALM`)
    Delay(Millis, Millis),
    /// a shop's till clock gains this many ms an hour (negative: loses)
    Drift { shop: String, per_hour: i64 },
    /// a shop's process stops at `at`, and starts again from its disk at
    /// `back`; None: it stays down for good
    Crash {
        shop: String,
        at: Millis,
        back: Option<Millis>,
    },
    /// a shop is cut off from the other two
    Cut {
        shop: String,
        from: Millis,
        until: Millis,
    },
    /// messages from one shop to another are lost, not the other way
    OneWay {
        from: String,
        to: String,
        start: Millis,
        until: Millis,
    },
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let end = secs(FAULTS_END);
        match self {
            Fault::Lose(p) => write!(f, "lose {p}% of messages until t={end}"),
            Fault::Duplicate(p) => {
                write!(f, "deliver {p}% of messages twice until t={end}")
            }
            Fault::Delay(lo, hi) => {
                write!(f, "delay each message {lo} to {hi} ms until t={end}")
            }
            Fault::Drift { shop, per_hour } => {
                let how = if *per_hour < 0 { "loses" } else { "gains" };
                write!(
                    f,
                    "{shop}'s clock {how} {} ms an hour",
                    per_hour.unsigned_abs()
                )
            }
            Fault::Crash { shop, at, back } => match back {
                Some(b) => write!(
                    f,
                    "{shop} crashes at t={}, restarts from its disk at t={}",
                    secs(*at),
                    secs(*b)
                ),
                None => write!(
                    f,
                    "{shop} crashes at t={} and stays down",
                    secs(*at)
                ),
            },
            Fault::Cut { shop, from, until } => write!(
                f,
                "{shop} cut off from t={} to t={}",
                secs(*from),
                secs(*until)
            ),
            Fault::OneWay {
                from,
                to,
                start,
                until,
            } => write!(
                f,
                "{from} cannot reach {to} from t={} to t={}",
                secs(*start),
                secs(*until)
            ),
        }
    }
}

/// The seed's schedule. Each kind of fault draws from its own stream, so
/// that changing how one kind is drawn never moves another.
pub fn schedule(seed: &str) -> Vec<Fault> {
    schedule_for(seed, &SHOPS)
}

/// The seed's schedule for these shops (chapter 9: five). For the three
/// shops of chapter 8 every draw is the same as before.
pub fn schedule_for(seed: &str, shops: &[&str]) -> Vec<Fault> {
    let n = shops.len() as u64;
    let mut out = Vec::new();
    let mut net = Stream::new(seed, "hunt/network");
    if net.chance(60) {
        out.push(Fault::Lose(net.between(1, 15)));
    }
    if net.chance(40) {
        out.push(Fault::Duplicate(net.between(1, 10)));
    }
    if net.chance(50) {
        let lo = net.between(1, 20);
        out.push(Fault::Delay(lo, lo + net.between(10, 200)));
    }
    let mut clock = Stream::new(seed, "hunt/clock");
    for &shop in shops {
        if clock.chance(20) {
            // up to 2% fast or slow
            let ms = clock.between(1, 72_000) as i64;
            let per_hour = if clock.chance(50) { ms } else { -ms };
            out.push(Fault::Drift {
                shop: shop.into(),
                per_hour,
            });
        }
    }
    let mut crash = Stream::new(seed, "hunt/crash");
    for _ in 0..crash.below(4) {
        let shop = shops[crash.below(n) as usize].to_string();
        let at = crash.between(0, FAULTS_END - 1);
        let back = (at + crash.between(100, 3_000)).min(FAULTS_END);
        out.push(Fault::Crash {
            shop,
            at,
            back: Some(back),
        });
    }
    if crash.chance(50) {
        let shop = shops[crash.below(n) as usize].to_string();
        let at = crash.between(0, FAULTS_END - 1);
        out.push(Fault::Crash {
            shop,
            at,
            back: None,
        });
    }
    let mut cut = Stream::new(seed, "hunt/cut");
    for _ in 0..cut.below(4) {
        let shop = shops[cut.below(n) as usize].to_string();
        let from = cut.between(0, FAULTS_END - 1);
        let until = (from + cut.between(200, 3_000)).min(FAULTS_END);
        out.push(Fault::Cut { shop, from, until });
    }
    for _ in 0..cut.below(3) {
        let a = cut.below(n) as usize;
        let b = (a + 1 + cut.below(n - 1) as usize) % n as usize;
        let start = cut.between(0, FAULTS_END - 1);
        let until = (start + cut.between(200, 3_000)).min(FAULTS_END);
        out.push(Fault::OneWay {
            from: shops[a].into(),
            to: shops[b].into(),
            start,
            until,
        });
    }
    out
}

/// The customers' requests: (time, shop, request), from the seed. Writes
/// carry their own id as the value, so every value written is new.
pub fn customers(seed: &str) -> Vec<(Millis, String, Kv)> {
    customers_for(seed, &SHOPS)
}

/// The customers' requests at these shops (chapter 9: five).
pub fn customers_for(seed: &str, shops: &[&str]) -> Vec<(Millis, String, Kv)> {
    let n = shops.len() as u64;
    let mut rng = Stream::new(seed, "hunt/customers");
    let mut out = Vec::new();
    for id in 1..=REQUESTS {
        let at = rng.between(100, UNTIL - 1_000);
        let shop = shops[rng.below(n) as usize].to_string();
        let key = 1 + rng.below(2) as i64;
        let req = match rng.below(10) {
            0..=4 => Kv::Write { id, key, value: id },
            5..=8 => Kv::Read { id, key },
            _ => Kv::Cas {
                id,
                key,
                from: rng.between(1, id as u64) as i64,
                to: id,
            },
        };
        out.push((at, shop, req));
    }
    out
}

/// A planted bug: something wrong on purpose, to see the hunt catch it.
/// It lives here, in the hunt's wrapper round the shop, never in the
/// node: quorate has no switch that turns one of its checks off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plant {
    /// a shop that has voted in a term says yes to the next candidate
    /// who asks in that term too: the wrapper turns the node's refusal
    /// ("voted for ruth in term 3") into a vote
    VoteTwice,
    /// chapters 4 to 7's PreVote, put back: a pre-candidate takes
    /// nothing from a refused pre-vote. The wrapper makes the refusal's
    /// term 0 on its way in, so the node, as chapter 8 fixed it, has no
    /// later term to learn from it
    PrevoteGap,
}

impl Plant {
    pub fn parse(s: &str) -> Result<Plant, String> {
        match s {
            "vote-twice" => Ok(Plant::VoteTwice),
            "prevote-gap" => Ok(Plant::PrevoteGap),
            _ => {
                Err(format!("no bug {s:?} to plant (vote-twice, prevote-gap)"))
            }
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Plant::VoteTwice => "vote-twice",
            Plant::PrevoteGap => "prevote-gap",
        }
    }
}

/// A shop in the hunt: chapter 7's Raft node, and the bug if one is planted.
pub struct Shop {
    pub raft: Raft,
    plant: Option<Plant>,
}

impl Node for Shop {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let input = match (self.plant, input) {
            (
                Some(Plant::PrevoteGap),
                Input::Message {
                    from,
                    msg: Msg::PreVoteReply { granted: false, .. },
                },
            ) => Input::Message {
                from,
                msg: Msg::PreVoteReply {
                    term: 0,
                    granted: false,
                },
            },
            (_, input) => input,
        };
        let out = self.raft.handle(now, input);
        match self.plant {
            Some(Plant::VoteTwice) => vote_twice(out),
            _ => out,
        }
    }

    fn status(&self) -> String {
        self.raft.status()
    }

    fn restart(&mut self, disk: &str) -> Result<(), String> {
        self.raft.restart(disk)
    }
}

/// The planted bug: a vote refused only because the shop already voted
/// in this term goes out as a yes.
fn vote_twice(out: Vec<Effect<Msg>>) -> Vec<Effect<Msg>> {
    let mut flip = false;
    out.into_iter()
        .map(|e| match e {
            Effect::Note(n) if n.contains("'s vote: voted for ") => {
                flip = true;
                let who = n.trim_start_matches("refused ");
                let who = who.split("'s vote").next().unwrap_or("?");
                Effect::Note(format!(
                    "votes for {who} as well (planted bug; {})",
                    n.split(": ").nth(1).unwrap_or("")
                ))
            }
            Effect::Send {
                to,
                msg:
                    Msg::Vote {
                        term,
                        granted: false,
                    },
            } if flip => {
                flip = false;
                Effect::Send {
                    to,
                    msg: Msg::Vote {
                        term,
                        granted: true,
                    },
                }
            }
            other => other,
        })
        .collect()
}

/// Which rule a run broke.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    ElectionSafety,
    LogMatching,
    LeaderCompleteness,
    StateMachineSafety,
    Linearizability,
    Liveness,
}

impl Rule {
    pub const ALL: [Rule; 6] = [
        Rule::ElectionSafety,
        Rule::LogMatching,
        Rule::LeaderCompleteness,
        Rule::StateMachineSafety,
        Rule::Linearizability,
        Rule::Liveness,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Rule::ElectionSafety => "election safety",
            Rule::LogMatching => "log matching",
            Rule::LeaderCompleteness => "leader completeness",
            Rule::StateMachineSafety => "state machine safety",
            Rule::Linearizability => "linearizability",
            Rule::Liveness => "liveness",
        }
    }
}

/// A broken rule: which, when, and what was seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    pub rule: Rule,
    pub at: Millis,
    pub what: String,
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{} broken at t={}: {}",
            self.rule.name(),
            secs(self.at),
            self.what
        )
    }
}

/// What the checks remember between events.
#[derive(Default)]
struct Watch {
    /// each term's leader, as first seen
    leaders: BTreeMap<Term, NodeId>,
    /// line i+1 as first seen committed, and the term of the shop that
    /// saw it (the line was committed in that term or an earlier one)
    committed: Vec<(Entry, Term)>,
}

/// A shop's ledger, line 1 first (the hunt takes no snapshots).
fn ledger(r: &Raft) -> Vec<&Entry> {
    (1..=r.last_index()).filter_map(|i| r.line(i)).collect()
}

/// "(7, term 1)": a ledger's last line.
fn last(r: &Raft) -> String {
    let n = r.last_index();
    let t = r.line(n).map_or(0, |e| e.term);
    format!("({n}, term {t})")
}

fn role(r: &Raft) -> &'static str {
    match r.role() {
        Role::Follower => "follower",
        Role::PreCandidate => "pre-candidate",
        Role::Candidate => "candidate",
        Role::Leader => "leader",
    }
}

impl Watch {
    /// The four rules of [P] Figure 3, on the shops as they are now.
    fn check(&mut self, sim: &Sim<Shop>) -> Option<Broken> {
        let now = sim.now;
        let broken = |rule, what| {
            Some(Broken {
                rule,
                at: now,
                what,
            })
        };
        let up: Vec<(&NodeId, &Raft)> = sim
            .nodes()
            .filter(|(n, _)| !sim.is_down(n))
            .map(|(n, s)| (n, &s.raft))
            .collect();
        // election safety
        for (name, r) in &up {
            if r.role() != Role::Leader {
                continue;
            }
            let first = self.leaders.entry(r.term()).or_insert((*name).clone());
            if first != *name {
                let what = format!(
                    "{first} and {name} are both leaders in term {}",
                    r.term()
                );
                return broken(Rule::ElectionSafety, what);
            }
        }
        // log matching: find the last line two ledgers agree on by term;
        // every line before it must be the same
        let all: Vec<(&NodeId, Vec<&Entry>)> =
            sim.nodes().map(|(n, s)| (n, ledger(&s.raft))).collect();
        for (i, (a, la)) in all.iter().enumerate() {
            for (b, lb) in &all[i + 1..] {
                let both = la.len().min(lb.len());
                let Some(k) =
                    (0..both).rev().find(|&k| la[k].term == lb[k].term)
                else {
                    continue;
                };
                if let Some(j) = (0..k).find(|&j| la[j] != lb[j]) {
                    let what = format!(
                        "{a} and {b} both have line {} of term {}, but \
                         differ at line {}",
                        k + 1,
                        la[k].term,
                        j + 1
                    );
                    return broken(Rule::LogMatching, what);
                }
            }
        }
        // state machine safety: what one shop commits at a number, every
        // shop commits there
        for (name, s) in sim.nodes() {
            let r = &s.raft;
            for i in 1..=r.commit_index() {
                let Some(e) = r.line(i) else { continue };
                let k = (i - 1) as usize;
                match self.committed.get(k) {
                    Some((first, _)) if first != e => {
                        let what = format!(
                            "{name} committed line {i} of term {}, but line \
                             {i} committed earlier was of term {}",
                            e.term, first.term
                        );
                        return broken(Rule::StateMachineSafety, what);
                    }
                    Some(_) => {}
                    None if k == self.committed.len() => {
                        self.committed.push((e.clone(), r.term()));
                    }
                    None => {}
                }
            }
        }
        // leader completeness
        for (name, r) in &up {
            if r.role() != Role::Leader {
                continue;
            }
            for (k, (e, seen)) in self.committed.iter().enumerate() {
                if r.term() > *seen && r.line(k as u64 + 1) != Some(e) {
                    let what = format!(
                        "{name} leads term {} without line {}, committed \
                         by term {seen}",
                        r.term(),
                        k + 1
                    );
                    return broken(Rule::LeaderCompleteness, what);
                }
            }
        }
        None
    }
}

/// The running shops have a leader they all follow, in its term.
fn settled(sim: &Sim<Shop>) -> bool {
    let up: Vec<(&NodeId, &Raft)> = sim
        .nodes()
        .filter(|(n, _)| !sim.is_down(n))
        .map(|(n, s)| (n, &s.raft))
        .collect();
    let Some((leader, l)) = up.iter().find(|(_, r)| r.role() == Role::Leader)
    else {
        return false;
    };
    up.iter().all(|(n, r)| {
        n == leader || (r.term() == l.term() && r.leader() == Some(*leader))
    })
}

/// Each running shop in a line: "alan follower in term 1, last line (7,
/// term 1)".
fn shops_now(sim: &Sim<Shop>) -> String {
    let mut cells = Vec::new();
    for (name, s) in sim.nodes() {
        let r = &s.raft;
        if sim.is_down(name) {
            cells.push(format!("{name} down"));
        } else {
            cells.push(format!(
                "{name} {} in term {}, last line {}",
                role(r),
                r.term(),
                last(r)
            ));
        }
    }
    cells.join("; ")
}

/// How to run one seed.
#[derive(Clone, Debug, Default)]
pub struct Setup {
    pub plant: Option<Plant>,
    /// keep the trace, from .0 to .1 ms
    pub trace: Option<(Millis, Millis)>,
}

/// What a run did.
pub struct Outcome {
    pub broken: Option<Broken>,
    /// events the simulator took
    pub events: u64,
    /// the trace lines kept
    pub trace: Vec<String>,
}

/// The shops, the network and the customers for `faults`.
fn build(seed: &str, faults: &[Fault], setup: &Setup) -> Sim<Shop> {
    let mut net = Faults::none(0);
    net.delay = CALM;
    for f in faults {
        match f {
            Fault::Lose(p) => net.lose = *p,
            Fault::Duplicate(p) => net.duplicate = *p,
            Fault::Delay(lo, hi) => net.delay = (*lo, *hi),
            _ => {}
        }
    }
    let mut sim = Sim::new(seed, net);
    if setup.trace.is_none() {
        sim.quiet();
    }
    sim.hide_timers();
    sim.hide_messages(Msg::is_heartbeat);
    let all: Vec<NodeId> = SHOPS.map(String::from).to_vec();
    for shop in SHOPS {
        let rng = Stream::new(seed, &format!("timeout/{shop}"));
        let raft = Raft::new(shop, &all, Timing::PAPER, Liveness::BOTH, rng)
            .with_reads(Reads::Index);
        let plant = setup.plant;
        sim.add(shop, Shop { raft, plant });
    }
    // the shop down for good, and when it went
    let gone = faults.iter().find_map(|f| match f {
        Fault::Crash {
            shop,
            at,
            back: None,
        } => Some((shop.clone(), *at)),
        _ => None,
    });
    for f in faults {
        match f {
            Fault::Drift { shop, per_hour } => {
                let mut c = TillClock::exact(0);
                c.gain_per_hour = *per_hour;
                sim.set_clock(shop, c);
            }
            Fault::Crash { shop, at, back } => {
                sim.crash_at(*at, shop);
                let stays = gone.as_ref().is_some_and(|(g, t)| {
                    g == shop && back.is_some_and(|b| b >= *t)
                });
                if let Some(b) = back.filter(|_| !stays) {
                    sim.restart_at(b, shop, true);
                }
            }
            Fault::Cut { shop, from, until } => sim.cut(Cut {
                side: vec![shop.clone()],
                from: *from,
                until: *until,
            }),
            Fault::OneWay {
                from,
                to,
                start,
                until,
            } => sim.cut_one_way(OneWay {
                from: from.clone(),
                to: to.clone(),
                start: *start,
                until: *until,
            }),
            _ => {}
        }
    }
    for (at, shop, req) in customers(seed) {
        sim.customer(at, &shop, Msg::Kv(req));
    }
    sim
}

/// One run of `seed` under `faults`: the rules after every event, the
/// checker at the end, a leader within the bound.
pub fn run(seed: &str, faults: &[Fault], setup: &Setup) -> Outcome {
    let mut sim = build(seed, faults, setup);
    let mut watch = Watch::default();
    let mut events = 0u64;
    let mut broken = None;
    // the faults
    while broken.is_none() && sim.next(FAULTS_END) {
        events += 1;
        broken = watch.check(&sim);
    }
    // calm: nothing lost, copied or slow; every crashed shop but the one
    // down for good starts again
    if broken.is_none() {
        let mut calm = Faults::none(0);
        calm.delay = CALM;
        sim.set_faults(calm);
        sim.heal();
        let gone = faults.iter().find_map(|f| match f {
            Fault::Crash {
                shop, back: None, ..
            } => Some(shop.clone()),
            _ => None,
        });
        for shop in SHOPS {
            if sim.is_down(shop) && gone.as_deref() != Some(shop) {
                sim.restart_at(FAULTS_END, shop, true);
            }
        }
    }
    let mut led = false;
    while broken.is_none() && sim.next(UNTIL) {
        events += 1;
        broken = watch.check(&sim);
        if !led && settled(&sim) {
            led = true;
        }
        if broken.is_none() && !led && sim.now > FAULTS_END + BOUND {
            let what = format!(
                "no leader that every running shop follows by t={}; {}",
                secs(FAULTS_END + BOUND),
                shops_now(&sim)
            );
            broken = Some(Broken {
                rule: Rule::Liveness,
                at: sim.now,
                what,
            });
        }
    }
    if broken.is_none() {
        let ops = linearize::from_counter(&sim.counter, |m| match m {
            Msg::Kv(k) => Some(k),
            _ => None,
        });
        for (key, v) in linearize::check_map(&ops, true, MOST) {
            if !v.linearizable {
                let how = if v.gave_up {
                    "the checker gave up on"
                } else {
                    "no order fits"
                };
                broken = Some(Broken {
                    rule: Rule::Linearizability,
                    at: sim.now,
                    what: format!(
                        "{how} key {key}'s history ({} operations)",
                        v.ops
                    ),
                });
                break;
            }
        }
    }
    let trace = match setup.trace {
        Some((from, to)) => sim
            .trace
            .iter()
            .filter(|l| in_window(l, from, to))
            .cloned()
            .collect(),
        None => Vec::new(),
    };
    Outcome {
        broken,
        events,
        trace,
    }
}

/// Is a trace line "t=6.120 ..." from `from` to `to` ms?
pub(crate) fn in_window(line: &str, from: Millis, to: Millis) -> bool {
    let Some(t) = line.strip_prefix("t=").and_then(|r| r.split(' ').next())
    else {
        return false;
    };
    let Some((s, ms)) = t.split_once('.') else {
        return false;
    };
    match (s.parse::<Millis>(), ms.parse::<Millis>()) {
        (Ok(s), Ok(ms)) => (from..=to).contains(&(s * 1000 + ms)),
        _ => false,
    }
}

/// Shrink a failing schedule: drop one fault at a time, last first, and
/// keep each drop after which the same rule still breaks; again until no
/// drop helps. Returns the numbers (from 1) of the faults kept, and how
/// many runs it took.
pub fn shrink(
    seed: &str,
    faults: &[Fault],
    rule: Rule,
    setup: &Setup,
) -> (Vec<usize>, u64) {
    let mut keep: Vec<usize> = (1..=faults.len()).collect();
    let mut runs = 0u64;
    loop {
        let mut dropped = false;
        for k in (0..keep.len()).rev() {
            let mut fewer = keep.clone();
            fewer.remove(k);
            let these: Vec<Fault> =
                fewer.iter().map(|&n| faults[n - 1].clone()).collect();
            runs += 1;
            let out = run(seed, &these, setup);
            if out.broken.is_some_and(|b| b.rule == rule) {
                keep = fewer;
                dropped = true;
            }
        }
        if !dropped {
            return (keep, runs);
        }
    }
}

fn setup_line(setup: &Setup) -> String {
    let mut s = format!(
        "3 shops ({}), election timeouts {}..{} ms, PreVote and CheckQuorum, \
         ReadIndex reads, {} customer requests; faults until t={}, then a \
         leader within {} ms",
        SHOPS.join(" "),
        Timing::PAPER.election.0,
        Timing::PAPER.election.1,
        REQUESTS,
        secs(FAULTS_END),
        BOUND
    );
    match setup.plant {
        Some(Plant::VoteTwice) => {
            s += "; planted bug: a shop votes again in a term it has voted in"
        }
        Some(Plant::PrevoteGap) => {
            s +=
                "; planted bug: chapter 7's PreVote, refusals taken for nothing"
        }
        None => {}
    }
    s
}

/// `quorate hunt`'s words.
#[derive(Default)]
struct Args {
    seeds: Option<(u64, u64)>,
    seed: Option<String>,
    keep: Option<Vec<usize>>,
    setup: Setup,
    no_shrink: bool,
}

pub(crate) fn range(s: &str) -> Result<(u64, u64), String> {
    let (a, b) = s.split_once("..").ok_or(format!("{s:?}: want FROM..TO"))?;
    let a: u64 = a.parse().map_err(|_| format!("{s:?}: want FROM..TO"))?;
    let b: u64 = b.parse().map_err(|_| format!("{s:?}: want FROM..TO"))?;
    if a > b {
        return Err(format!("{s:?}: FROM is after TO"));
    }
    Ok((a, b))
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    let mut words = args.iter();
    while let Some(w) = words.next() {
        let mut value = || words.next().ok_or(format!("{w} needs a value"));
        match w.as_str() {
            "--seeds" => out.seeds = Some(range(value()?)?),
            "--seed" => out.seed = Some(value()?.clone()),
            "--keep" => {
                let mut keep = Vec::new();
                for n in value()?.split(',').filter(|s| !s.is_empty()) {
                    keep.push(n.parse().map_err(|_| {
                        format!("--keep: {n:?} is not a fault's number")
                    })?);
                }
                out.keep = Some(keep);
            }
            "--trace" => out.setup.trace = Some(range(value()?)?),
            "--plant" => out.setup.plant = Some(Plant::parse(value()?)?),
            "--no-shrink" => out.no_shrink = true,
            _ => return Err(format!("unknown argument {w:?}")),
        }
    }
    if out.seeds.is_some() == out.seed.is_some() {
        return Err("say --seeds FROM..TO or --seed SEED".into());
    }
    Ok(out)
}

/// `quorate hunt --seeds FROM..TO`: every seed, a line for each that
/// breaks a rule, and the counts.
fn sweep(from: u64, to: u64, setup: &Setup) {
    println!("hunting seeds {from} to {to}: {}", setup_line(setup));
    let mut by_rule: BTreeMap<Rule, Vec<u64>> = BTreeMap::new();
    let mut events = 0u64;
    for n in from..=to {
        let seed = n.to_string();
        let out = run(&seed, &schedule(&seed), setup);
        events += out.events;
        if let Some(b) = out.broken {
            println!("seed {seed}: {b}");
            by_rule.entry(b.rule).or_default().push(n);
        }
    }
    let total = to - from + 1;
    let failed: usize = by_rule.values().map(Vec::len).sum();
    println!(
        "{total} seeds, {events} events: {} passed, {failed} broke a rule",
        total as usize - failed
    );
    for rule in Rule::ALL {
        let seeds = by_rule.get(&rule).map_or(&[][..], Vec::as_slice);
        let first = match seeds.first() {
            Some(s) => format!(" (first: seed {s})"),
            None => String::new(),
        };
        println!("  {:<21} {}{first}", rule.name(), seeds.len());
    }
}

/// `quorate hunt --seed SEED [--keep ...]`: one seed, its schedule and
/// result, and, if it broke a rule, the schedule shrunk.
fn one(seed: &str, args: &Args) {
    let all = schedule(seed);
    println!("seed {seed}: {}", setup_line(&args.setup));
    let faults: Vec<(usize, Fault)> = match &args.keep {
        None => all
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, f)| (i + 1, f))
            .collect(),
        Some(keep) => keep
            .iter()
            .filter_map(|&n| all.get(n.wrapping_sub(1)).map(|f| (n, f.clone())))
            .collect(),
    };
    match &args.keep {
        None => println!("the seed's schedule, {} fault(s):", all.len()),
        Some(_) => println!(
            "faults kept: {} of the seed's {}:",
            faults.len(),
            all.len()
        ),
    }
    for (n, f) in &faults {
        println!("  {n:>2}  {f}");
    }
    let these: Vec<Fault> = faults.iter().map(|(_, f)| f.clone()).collect();
    let out = run(seed, &these, &args.setup);
    for line in &out.trace {
        println!("{line}");
    }
    println!("{} events", out.events);
    let Some(b) = out.broken else {
        println!("every rule held");
        return;
    };
    println!("{b}");
    if args.no_shrink || args.setup.trace.is_some() {
        return;
    }
    let (keep, runs) = shrink(seed, &these, b.rule, &args.setup);
    let numbers: Vec<usize> = keep.iter().map(|&k| faults[k - 1].0).collect();
    println!(
        "shrunk in {runs} runs: {} of {} fault(s) still break {}:",
        numbers.len(),
        faults.len(),
        b.rule.name()
    );
    for (n, f) in keep.iter().map(|&k| &faults[k - 1]) {
        println!("  {n:>2}  {f}");
    }
    let shrunk: Vec<Fault> =
        keep.iter().map(|&k| faults[k - 1].1.clone()).collect();
    if let Some(b) = run(seed, &shrunk, &args.setup).broken {
        println!("{b}");
    }
    let list: Vec<String> = numbers.iter().map(|n| n.to_string()).collect();
    let plant = match args.setup.plant {
        Some(p) => format!(" --plant {}", p.name()),
        None => String::new(),
    };
    println!(
        "replay: cargo run -q --release -- hunt --seed {seed} --keep {}{plant}",
        if list.is_empty() {
            "''".to_string()
        } else {
            list.join(",")
        }
    );
}

pub fn main(args: &[String]) -> Result<(), String> {
    // chapter 9: `--protocol epaxos` hunts EPaxos* on five shops;
    // chapter 10: `--protocol pbft`, PBFT on four shops with a liar
    if let Some(k) = args.iter().position(|a| a == "--protocol") {
        let mut rest = args.to_vec();
        let p = rest.get(k + 1).cloned().ok_or("--protocol needs a value")?;
        rest.drain(k..k + 2);
        return match p.as_str() {
            "raft" => main(&rest),
            "epaxos" => crate::leaderless::hunt::main(&rest),
            "pbft" => crate::bft::hunt::main(&rest),
            _ => Err(format!("--protocol {p}: raft, epaxos or pbft")),
        };
    }
    let a = parse(args)?;
    match (&a.seeds, &a.seed) {
        (Some((from, to)), _) => sweep(*from, *to, &a.setup),
        (_, Some(seed)) => one(seed, &a),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_gives_the_same_schedule_and_run() {
        assert_eq!(schedule("17"), schedule("17"));
        let s = Setup::default();
        let a = run("17", &schedule("17"), &s);
        let b = run("17", &schedule("17"), &s);
        assert_eq!(a.events, b.events);
        assert_eq!(a.broken, b.broken);
    }

    #[test]
    fn a_calm_run_breaks_no_rule() {
        let out = run("1", &[], &Setup::default());
        assert_eq!(out.broken, None);
    }

    /// Chapter 8's hunt, before and after the fix: seed 228 stalls with
    /// chapter 7's PreVote and elects a leader with chapter 8's.
    #[test]
    fn seed_228_stalls_only_with_the_prevote_gap() {
        let gap = Setup {
            plant: Some(Plant::PrevoteGap),
            trace: None,
        };
        let out = run("228", &schedule("228"), &gap);
        assert_eq!(out.broken.map(|b| b.rule), Some(Rule::Liveness));
        let out = run("228", &schedule("228"), &Setup::default());
        assert_eq!(out.broken, None);
    }

    /// The planted bug is caught, and the shrunk schedule still shows it.
    #[test]
    fn the_hunt_catches_a_shop_that_votes_twice() {
        let twice = Setup {
            plant: Some(Plant::VoteTwice),
            trace: None,
        };
        let faults = schedule("3");
        let out = run("3", &faults, &twice);
        assert_eq!(out.broken.map(|b| b.rule), Some(Rule::ElectionSafety));
        let (keep, _) = shrink("3", &faults, Rule::ElectionSafety, &twice);
        assert_eq!(keep, [2]);
        assert_eq!(run("3", &faults, &Setup::default()).broken, None);
    }

    #[test]
    fn the_window_reads_trace_times() {
        assert!(in_window("t=6.120 tom      x", 6_000, 6_200));
        assert!(!in_window("t=6.201 tom      x", 6_000, 6_200));
        assert!(!in_window("at the end", 0, 10_000));
    }
}
