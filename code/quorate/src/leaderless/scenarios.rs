//! Chapter 9's scenarios: market day.
//!
//!   market         EPaxos*: a write no one else touches, then two writes
//!                  to one key from Tom and Alan 10 ms apart
//!   market-accord  the same customers, Accord-style; then the two writes
//!                  again with a 70 ms reorder buffer
//!   market-crash   Tom takes a write and crashes before any answer; the
//!                  others recover his command; Tom comes back
//!   market-far     the five shops at the world lab's distances: Raft
//!                  with its leader in London, EPaxos* and Accord-style,
//!                  a write at each shop every second, with no key shared
//!                  and with a shared key
//!
//! Every message takes 60 ms in the first three, so the times can be
//! worked by hand; `market-far` draws each delay from the seed, from half
//! the measured round trip to 10% more.

use std::collections::BTreeMap;

use super::accord::{self, Accord};
use super::epaxos::{self, EPaxos, Timing};
use super::{PLACES, SHOPS, shops, writes};
use crate::node::{Millis, Node};
use crate::raft::kv::Kv;
use crate::raft::node::{Liveness, Raft, Timing as RaftTiming};
use crate::rng::Stream;
use crate::scenario::Rates;
use crate::sim::{Faults, Sim, secs};
use crate::wan::Wan;

/// The world lab's round trips (code/lab/world-rtt.tsv).
const WORLD_RTT: &str = include_str!("../../../lab/world-rtt.tsv");

/// Spread on top of half a measured round trip, percent.
const JITTER: u64 = 10;

fn calm(rates: &Rates) -> Faults {
    rates.over(Faults::none(60))
}

fn epaxos_shops(seed: &str, faults: Faults, timing: Timing) -> Sim<EPaxos> {
    let mut sim = Sim::new(seed, faults);
    for s in SHOPS {
        let rng = Stream::new(seed, &format!("recover/{s}"));
        sim.add(s, EPaxos::new(s, &shops(), timing, rng));
    }
    sim.hide_timers();
    sim
}

fn accord_shops(seed: &str, faults: Faults, hold: Millis) -> Sim<Accord> {
    let mut sim = Sim::new(seed, faults);
    for s in SHOPS {
        sim.add(s, Accord::new(s, &shops(), hold));
    }
    sim.hide_timers();
    sim
}

/// Chapter 7's checker on the customers' requests and answers.
fn verdict<M>(
    sim_counter: &[crate::sim::Said<M>],
    kv: impl Fn(&M) -> Option<&Kv>,
) -> Vec<String> {
    let ops = crate::linearize::from_counter(sim_counter, kv);
    let mut out =
        vec!["the checker, on the customers' requests and answers:".into()];
    out.extend(
        crate::linearize::report(&ops, true, u64::MAX)
            .into_iter()
            .map(|l| format!("  {l}")),
    );
    out
}

fn epaxos_kv(m: &epaxos::Msg) -> Option<&Kv> {
    match m {
        epaxos::Msg::Kv(k) => Some(k),
        _ => None,
    }
}

fn accord_kv(m: &accord::Msg) -> Option<&Kv> {
    match m {
        accord::Msg::Kv(k) => Some(k),
        _ => None,
    }
}

fn w(id: i64, key: i64) -> Kv {
    Kv::Write { id, key, value: id }
}

/// The customers of `market` and `market-accord`: ruth's write to key 1
/// at t=0.000; tom's to key 0 at t=1.000, alan's to key 0 at t=1.010.
fn market_customers() -> Vec<(Millis, &'static str, Kv)> {
    let tom = Kv::Write {
        id: 1,
        key: 0,
        value: 10,
    };
    let alan = Kv::Write {
        id: 1,
        key: 0,
        value: 20,
    };
    vec![
        (0, "ruth", w(1, 1)),
        (1_000, "tom", tom),
        (1_010, "alan", alan),
    ]
}

/// Each shop's order of execution, one line each.
fn orders<N: Node>(
    sim: &Sim<N>,
    order: impl Fn(&N) -> Vec<String>,
) -> Vec<String> {
    let mut out = vec!["each shop's order of execution:".to_string()];
    for s in SHOPS {
        if let Some(n) = sim.node(s) {
            out.push(format!("  {s:<8} {}", order(n).join(", ")));
        }
    }
    out
}

fn epaxos_order(n: &EPaxos) -> Vec<String> {
    n.order().iter().map(|(i, _)| i.to_string()).collect()
}

fn accord_order(n: &Accord) -> Vec<String> {
    n.order().iter().map(|(i, _)| i.to_string()).collect()
}

/// §9.2 to §9.4: EPaxos* on five shops.
pub fn market(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = epaxos_shops(seed, calm(rates), Timing::NEAR);
    for (at, s, req) in market_customers() {
        sim.customer(at, s, epaxos::Msg::Kv(req));
    }
    let mut out = vec![
        format!("scenario market: {}", sim.describe()),
        "EPaxos* on five shops (ruth, tom, alan, jess, depot): f = 2, e = 2; \
         3 answers decide, 3 that agree commit on the fast path"
            .into(),
        "customers: ruth writes key 1 = 1 at t=0.000; tom writes key 0 = \
         10 at t=1.000, alan writes key 0 = 20 at t=1.010"
            .into(),
    ];
    sim.run(3_000);
    out.append(&mut sim.trace.clone());
    out.append(&mut sim.finish());
    out.extend(orders(&sim, epaxos_order));
    out.extend(verdict(&sim.counter, epaxos_kv));
    out
}

/// §9.5: the same customers, Accord-style: without a reorder buffer, then
/// with one of 70 ms.
pub fn market_accord(seed: &str, rates: &Rates) -> Vec<String> {
    let mut out = Vec::new();
    for hold in [0, 70] {
        let mut sim = accord_shops(seed, calm(rates), hold);
        for (at, s, req) in market_customers() {
            sim.customer(at, s, accord::Msg::Kv(req));
        }
        out.push(format!("scenario market-accord: {}", sim.describe()));
        out.push(match hold {
            0 => "Accord-style on five shops: 4 that take the leader's \
                  timestamp commit on the fast path; else 3 answers, the \
                  latest timestamp, a round to accept it; no reorder buffer"
                .into(),
            h => format!(
                "the same, with a reorder buffer: a shop holds a PreAccept \
                 until its clock passes the timestamp + {h} ms"
            ),
        });
        out.push(
            "customers: ruth writes key 1 = 1 at t=0.000; tom writes key 0 \
             = 10 at t=1.000, alan writes key 0 = 20 at t=1.010"
                .into(),
        );
        sim.run(3_000);
        out.append(&mut sim.trace.clone());
        out.append(&mut sim.finish());
        out.extend(orders(&sim, accord_order));
        out.extend(verdict(&sim.counter, accord_kv));
    }
    out
}

/// §9.6: tom takes a write and crashes 70 ms later, after his PreAccepts
/// have arrived and before any answer is back; at t=2.000 he starts
/// again from his disk.
pub fn market_crash(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = epaxos_shops(seed, calm(rates), Timing::NEAR);
    sim.customer(0, "tom", epaxos::Msg::Kv(w(1, 2)));
    sim.crash_at(70, "tom");
    sim.restart_at(2_000, "tom", true);
    let p = Timing::NEAR.patience;
    let mut out = vec![
        format!("scenario market-crash: {}", sim.describe()),
        format!(
            "EPaxos* on five shops; a shop recovers a command not committed \
             {p} ms (plus a draw from 0 to {p} ms) after it last heard of it"
        ),
        "customers: tom writes key 2 at t=0.000; tom crashes at t=0.070 \
         and restarts from his disk at t=2.000"
            .into(),
    ];
    sim.run(3_000);
    out.append(&mut sim.trace.clone());
    out.append(&mut sim.finish());
    out.extend(orders(&sim, epaxos_order));
    out.extend(verdict(&sim.counter, epaxos_kv));
    out
}

/// §9.6: why a recovery validates (the paper's Example 6, on five
/// shops). Tom's PreAccept for tom.1 reaches only Alan, and Tom's shop
/// goes down. Ruth's write to the same key commits on the fast path
/// without tom.1, Alan and Ruth cut off from each other. Alan recovers
/// tom.1 from Alan, Depot and Jess. Then Jess reads the key, and later
/// Alan. Run twice:
/// EPaxos* as it is, then with a ValidateOK that never names a command
/// against (the hunt's `no-validation`).
pub fn market_recover(seed: &str, rates: &Rates) -> Vec<String> {
    use super::hunt::{Plant, Shop};
    use crate::sim::OneWay;
    let mut out = Vec::new();
    for plant in [None, Some(Plant::NoValidation)] {
        let mut sim: Sim<Shop> = Sim::new(seed, calm(rates));
        for s in SHOPS {
            let rng = Stream::new(seed, &format!("recover/{s}"));
            let node = EPaxos::new(s, &shops(), Timing::NEAR, rng);
            sim.add(s, Shop::new(node, plant));
        }
        sim.hide_timers();
        let one_way = |from: &str, to: &str, until| OneWay {
            from: from.into(),
            to: to.into(),
            start: 0,
            until,
        };
        for to in ["ruth", "jess", "depot"] {
            sim.cut_one_way(one_way("tom", to, 100));
        }
        sim.cut_one_way(one_way("alan", "ruth", 800));
        sim.cut_one_way(one_way("ruth", "alan", 800));
        sim.crash_at(50, "tom");
        let write = |value| Kv::Write {
            id: 1,
            key: 0,
            value,
        };
        sim.customer(0, "tom", epaxos::Msg::Kv(write(10)));
        sim.customer(10, "ruth", epaxos::Msg::Kv(write(20)));
        let read = epaxos::Msg::Kv(Kv::Read { id: 1, key: 0 });
        sim.customer(1_000, "jess", read.clone());
        sim.customer(2_000, "alan", read);
        out.push(format!("scenario market-recover: {}", sim.describe()));
        out.push(match plant {
            None => "EPaxos* as it is".to_string(),
            Some(_) => "the same, but every ValidateOK sent says nothing \
                        stands against (the hunt's planted bug no-validation)"
                .to_string(),
        });
        out.push(
            "customers: tom writes key 0 = 10 at t=0.000, ruth writes key 0 = \
             20 at t=0.010, jess reads key 0 at t=1.000, alan at t=2.000; tom's messages to \
             ruth, jess and depot are lost until t=0.100; tom crashes at \
             t=0.050 and stays down; alan and ruth cannot reach each other \
             until t=0.800"
                .into(),
        );
        sim.run(3_000);
        out.append(&mut sim.trace.clone());
        out.append(&mut sim.finish());
        out.extend(orders(&sim, |n: &Shop| epaxos_order(&n.node)));
        out.extend(verdict(&sim.counter, epaxos_kv));
    }
    out
}

/// One trace line's time in ms, shop and words.
fn parts(line: &str) -> Option<(Millis, &str, &str)> {
    let rest = line.strip_prefix("t=")?;
    let (t, rest) = rest.split_once(' ')?;
    let (s, ms) = t.split_once('.')?;
    let at = s.parse::<Millis>().ok()? * 1000 + ms.parse::<Millis>().ok()?;
    let rest = rest.trim_start();
    let (who, what) = rest.split_once(' ')?;
    Some((at, who, what.trim_start()))
}

/// Each shop's waits ("answers customer's request N after T ms"),
/// answered from `from` to before `before`, sorted.
pub fn waits(
    trace: &[String],
    from: Millis,
    before: Millis,
) -> BTreeMap<String, Vec<u64>> {
    let mut out: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for line in trace {
        let Some((at, who, what)) = parts(line) else {
            continue;
        };
        if at < from || at >= before {
            continue;
        }
        let Some(rest) = what.strip_prefix("answers customer's request ")
        else {
            continue;
        };
        let ms = rest
            .split(" after ")
            .nth(1)
            .and_then(|m| m.strip_suffix(" ms"));
        if let Some(Ok(ms)) = ms.map(str::parse::<u64>) {
            out.entry(who.to_string()).or_default().push(ms);
        }
    }
    for v in out.values_mut() {
        v.sort_unstable();
    }
    out
}

/// The middle of a sorted list (the lower of the two middles).
pub fn median(v: &[u64]) -> Option<u64> {
    if v.is_empty() {
        None
    } else {
        Some(v[(v.len() - 1) / 2])
    }
}

/// Where each shop is, in the book's order of places.
fn place_of(s: &str) -> &'static str {
    PLACES.iter().find(|(n, _)| *n == s).map_or("?", |(_, p)| p)
}

/// One protocol's run at the world's distances: its waits, and its fast
/// and slow paths (none for Raft).
struct Far {
    name: String,
    waits: BTreeMap<String, Vec<u64>>,
    paths: Option<(u64, u64)>,
    tangles: usize,
    unanswered: usize,
}

const FAR_FROM: Millis = 3_000;
const FAR_TO: Millis = 23_000;
const FAR_END: Millis = 26_000;
/// The shares of writes that go to the shared key 0.
pub const FAR_SHARED: [u64; 3] = [0, 50, 100];

fn far_wan(rates: &Rates) -> Result<Wan, String> {
    match &rates.wan {
        Some(w) => Ok(w.clone()),
        None => Wan::parse(WORLD_RTT, &PLACES, JITTER),
    }
}

/// How many writes the customers ask for in a run.
fn count_asked(seed: &str, shared: u64) -> usize {
    writes(&shops(), 1_000, FAR_FROM, FAR_TO, shared, seed).len()
}

fn far_raft(seed: &str, wan: &Wan, shared: u64) -> Far {
    let mut sim: Sim<Raft> = Sim::new(seed, Faults::none(0));
    sim.set_wan(wan.clone());
    for s in SHOPS {
        let rng = Stream::new(seed, &format!("timeout/{s}"));
        let mut t = RaftTiming::ETCD;
        if s == "ruth" {
            t = t.preferred();
        }
        sim.add(s, Raft::new(s, &shops(), t, Liveness::BOTH, rng));
    }
    sim.hide_timers();
    sim.hide_messages(|_| true);
    for (at, s, req) in writes(&shops(), 1_000, FAR_FROM, FAR_TO, shared, seed)
    {
        sim.customer(at, &s, crate::raft::Msg::Kv(req));
    }
    sim.run(FAR_END);
    let waits = waits(&sim.trace, 0, FAR_END);
    let answered: usize = waits.values().map(Vec::len).sum();
    Far {
        name: "raft".into(),
        unanswered: count_asked(seed, shared) - answered,
        waits,
        paths: None,
        tangles: 0,
    }
}

fn far_epaxos(seed: &str, wan: &Wan, shared: u64) -> Far {
    let mut sim = epaxos_shops(seed, Faults::none(0), Timing::WORLD);
    sim.set_wan(wan.clone());
    sim.hide_messages(|_| true);
    for (at, s, req) in writes(&shops(), 1_000, FAR_FROM, FAR_TO, shared, seed)
    {
        sim.customer(at, &s, epaxos::Msg::Kv(req));
    }
    sim.run(FAR_END);
    let paths = sim.nodes().fold((0, 0), |(f, s), (_, n)| {
        let (a, b) = n.paths();
        (f + a, s + b)
    });
    let waits = waits(&sim.trace, 0, FAR_END);
    let answered: usize = waits.values().map(Vec::len).sum();
    // a tangle: commands that depend on each other, noted once by each
    // shop that executes them; counted at ruth
    let tangles = sim
        .trace
        .iter()
        .filter(|l| {
            parts(l).is_some_and(|(_, who, what)| {
                who == "ruth"
                    && what.ends_with(
                        "depend on each other: executed in name order",
                    )
            })
        })
        .count();
    Far {
        name: "epaxos*".into(),
        unanswered: count_asked(seed, shared) - answered,
        waits,
        paths: Some(paths),
        tangles,
    }
}

fn far_accord(seed: &str, wan: &Wan, shared: u64) -> Far {
    let mut sim = accord_shops(seed, Faults::none(0), 0);
    sim.set_wan(wan.clone());
    sim.hide_messages(|_| true);
    for (at, s, req) in writes(&shops(), 1_000, FAR_FROM, FAR_TO, shared, seed)
    {
        sim.customer(at, &s, accord::Msg::Kv(req));
    }
    sim.run(FAR_END);
    let paths = sim.nodes().fold((0, 0), |(f, s), (_, n)| {
        let (a, b) = n.paths();
        (f + a, s + b)
    });
    let waits = waits(&sim.trace, 0, FAR_END);
    let answered: usize = waits.values().map(Vec::len).sum();
    Far {
        name: "accord".into(),
        unanswered: count_asked(seed, shared) - answered,
        waits,
        paths: Some(paths),
        tangles: 0,
    }
}

/// The table's columns: the shops from west... in the book's order of
/// places (london, us-east, us-west, mumbai, sydney).
fn column_shops() -> Vec<&'static str> {
    PLACES.iter().map(|(s, _)| *s).collect()
}

fn far_lines(runs: &[(u64, Far)]) -> Vec<String> {
    let cols = column_shops();
    let mut out = Vec::new();
    let mut head = format!("{:<22}", "median wait, ms");
    for s in &cols {
        head += &format!("{s:>9}");
    }
    out.push(head);
    let mut head2 = format!("{:<22}", "");
    for s in &cols {
        head2 += &format!("{:>9}", place_of(s));
    }
    out.push(head2);
    for (shared, f) in runs {
        let mut row =
            format!("{:<22}", format!("{} {}% shared", f.name, shared));
        for s in &cols {
            let m = f.waits.get(*s).and_then(|v| median(v));
            row += &match m {
                Some(m) => format!("{m:>9}"),
                None => format!("{:>9}", "-"),
            };
        }
        out.push(row);
    }
    out.push(
        "each run in full: answers, fastest and slowest wait at each shop"
            .into(),
    );
    for (shared, f) in runs {
        let mut line = format!("  {} {}% shared:", f.name, shared);
        for s in &cols {
            let v = f.waits.get(*s).cloned().unwrap_or_default();
            match (v.first(), v.last()) {
                (Some(a), Some(b)) => {
                    line += &format!(" {s} {} ({a}..{b});", v.len())
                }
                _ => line += &format!(" {s} 0;"),
            }
        }
        if let Some((fast, slow)) = f.paths {
            line += &format!(" fast path {fast}, slow path {slow};");
        }
        if f.name == "epaxos*" {
            line += &format!(" tangles {};", f.tangles);
        }
        line += &format!(" unanswered {}", f.unanswered);
        out.push(line);
    }
    out
}

/// §9.7: the five shops at the world lab's distances.
pub fn market_far(seed: &str, rates: &Rates) -> Vec<String> {
    let wan = match far_wan(rates) {
        Ok(w) => w,
        Err(e) => return vec![format!("scenario market-far: {e}")],
    };
    let places: Vec<String> =
        PLACES.iter().map(|(s, p)| format!("{s} {p}")).collect();
    let mut out = vec![
        format!(
            "scenario market-far: seed {seed}; each message takes half the \
             measured round trip between its two places, up to {JITTER}% more \
             (code/lab/world-rtt.tsv)"
        ),
        format!("places: {}", places.join(", ")),
        format!(
            "customers: a write at each shop every second from t={} to \
             before t={} (alan at .000, depot .200, jess .400, ruth .600, \
             tom .800), to the shop's own key or, the run's share of the \
             time, to key 0, which every shop writes",
            secs(FAR_FROM),
            secs(FAR_TO)
        ),
        "raft: etcd's timings, ruth's election timeouts half the others' \
         so the leader is in London; epaxos*: patience 2000 ms; accord: no \
         reorder buffer"
            .into(),
    ];
    let mut runs = Vec::new();
    for shared in FAR_SHARED {
        runs.push((shared, far_raft(seed, &wan, shared)));
        runs.push((shared, far_epaxos(seed, &wan, shared)));
        runs.push((shared, far_accord(seed, &wan, shared)));
    }
    out.extend(far_lines(&runs));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(lines: &[String], want: &str) -> bool {
        lines.iter().any(|l| l.contains(want))
    }

    #[test]
    fn market_ties_tom_and_alan_and_every_shop_agrees() {
        let out = market("swaledale", &Rates::default());
        assert!(has(&out, "ruth.1: fast path, 3 of 5 agree on deps {}"));
        let order: Vec<&String> = out
            .iter()
            .filter(|l| l.starts_with("  ") && l.contains("ruth.1, "))
            .collect();
        assert_eq!(order.len(), 5);
        assert!(order.iter().all(|l| l[11..] == order[0][11..]));
    }

    #[test]
    fn the_crashed_command_is_kept() {
        let out = market_crash("swaledale", &Rates::default());
        assert!(has(&out, "validates deps {}"));
        assert!(has(&out, "executes tom.1: write key 2 = 1"));
    }

    #[test]
    fn far_is_the_same_twice() {
        let a = market_far("swaledale", &Rates::default());
        assert_eq!(a, market_far("swaledale", &Rates::default()));
    }
}
