//! Chapter 7's scenarios: how many sacks are left?
//!
//!   stale-read  the leader is cut off and a new one elected; a customer
//!               reads at the old leader: answered alone, by ReadIndex,
//!               and under a lease. The checker's verdict ends each run
//!   lease-drift the lease run again, the old leader's till running slow,
//!               far past the drift the lease allows for
//!   read-cost   london, us-east and mumbai: a customer reads at each shop
//!               every second, as ledger lines, by ReadIndex, by lease
//!
//! CheckQuorum is off in stale-read and lease-drift, so the old leader
//! believes it leads until the cut heals: each way of reading must be safe
//! without help from it. Every election timeout comes from the seed.

use super::ledger::{ledger_tail, waits_of};
use super::node::{Liveness, Raft, Reads, Role, Timing};
use super::scenarios::{
    JITTER, PLACES, SHOPS, WORLD_RTT, calm, head, report, roles, runs, shops,
};
use super::{Msg, kv::Kv};
use crate::clock::{HOUR, TillClock};
use crate::linearize;
use crate::node::{Millis, NodeId};
use crate::rng::Stream;
use crate::scenario::Rates;
use crate::sim::{Cut, Sim};
use crate::wan::Wan;

/// The lease the simulator's shops keep, and the drift it allows for.
pub const LEASE: Millis = 1_000;
pub const DRIFT: Millis = 10;

/// The lease reads the scenarios use.
pub const LEASED: Reads = Reads::Lease {
    lease: LEASE,
    drift: DRIFT,
};

/// Three shops answering reads as `reads` says.
fn three_reading(
    seed: &str,
    rates: &Rates,
    timing: Timing,
    live: Liveness,
    reads: Reads,
    prefer: Option<&str>,
) -> Sim<Raft> {
    let mut sim = Sim::new(seed, calm(rates));
    if let Some(wan) = &rates.wan {
        sim.set_wan(wan.clone());
    }
    for shop in SHOPS {
        let rng = Stream::new(seed, &format!("timeout/{shop}"));
        let mut t = timing;
        t.election = rates.timeout.unwrap_or(t.election);
        if prefer == Some(shop) {
            t = t.preferred();
        }
        let node = Raft::new(shop, &shops(), t, live, rng).with_reads(reads);
        sim.add(shop, node);
    }
    sim.hide_timers();
    sim.hide_messages(Msg::is_heartbeat);
    sim
}

/// The customers' requests and answers, checked: the checker's lines.
pub fn verdict(sim: &Sim<Raft>) -> Vec<String> {
    let ops = linearize::from_counter(&sim.counter, |m| match m {
        Msg::Kv(k) => Some(k),
        _ => None,
    });
    let mut out =
        vec!["the checker, on the customers' requests and answers:".into()];
    out.extend(
        linearize::report(&ops, true, u64::MAX)
            .into_iter()
            .map(|l| format!("  {l}")),
    );
    out
}

/// One stale-read run: a customer at the leader found at 1.000 writes
/// key 1 = 5; from 1.150 to 4.000 that shop is cut off; customers read
/// key 1 there at 1.500, 1.900 and 2.500; a customer at a second shop
/// writes key 1 = 6 at 1.700, and one at the third reads it at 2.600.
fn stale_run(
    seed: &str,
    rates: &Rates,
    name: &str,
    reads: Reads,
    slow: Option<i64>,
) -> Vec<String> {
    let timing = Timing::PAPER;
    let live = Liveness::PREVOTE;
    let mut sim = three_reading(seed, rates, timing, live, reads, None);
    let mut out = head(name, &sim, timing, rates, live);
    out.push(reads.name());
    let Some((old, near, far)) = roles(&mut sim, 1_000) else {
        out.push("no leader by t=1.000".into());
        return out;
    };
    if let Some(gain) = slow {
        // the old leader's till, from 1.000 on, gains `gain` ms an hour
        let at = 1_000;
        sim.set_clock(
            &old,
            TillClock {
                start: 0,
                gain_per_hour: gain,
                set_at: at,
            },
        );
        out.push(format!(
            "from t=1.000 {old}'s till loses {} ms every second",
            -gain / (HOUR / 1000)
        ));
    }
    out.push(format!(
        "customers: at t=1.000 at {old}, write key 1 = 5; from t=1.150 to \
         t=4.000 {old} is cut off from both others; at {old}, read key 1 at \
         t=1.500, t=1.900 and t=2.500; at t=1.700 at {near}, write key 1 = \
         6; at t=2.600 at {far}, read key 1"
    ));
    let w = |id, value| Msg::Kv(Kv::Write { id, key: 1, value });
    let r = |id| Msg::Kv(Kv::Read { id, key: 1 });
    sim.customer(1_000, &old, w(1, 5));
    sim.cut(Cut {
        side: vec![old.clone()],
        from: 1_150,
        until: 4_000,
    });
    sim.customer(1_500, &old, r(2));
    sim.customer(1_700, &near, w(3, 6));
    sim.customer(1_900, &old, r(4));
    sim.customer(2_500, &old, r(5));
    sim.customer(2_600, &far, r(6));
    let mut out = report(out, &mut sim, 5_000);
    out.extend(verdict(&sim));
    out
}

/// §7.1, §7.3 and §7.4: the same cut, read three ways.
pub fn stale_read(seed: &str, rates: &Rates) -> Vec<String> {
    let all = [
        ("stale-read, alone", Reads::Alone),
        ("stale-read, ReadIndex", Reads::Index),
        ("stale-read, lease", LEASED),
    ];
    runs(
        all.iter()
            .map(|(name, reads)| stale_run(seed, rates, name, *reads, None))
            .collect(),
    )
}

/// §7.5: the lease run, the old leader's till losing 600 ms a second.
pub fn lease_drift(seed: &str, rates: &Rates) -> Vec<String> {
    let gain = -HOUR * 6 / 10;
    stale_run(seed, rates, "lease-drift", LEASED, Some(gain))
}

/// A read at each shop every `every` ms from `from` to `until`, the
/// shops a third of `every` apart. Shop k (in name order) reads key k + 1;
/// a read's number is 100001, 100002, ... at each shop.
pub fn reads_at(
    all: &[NodeId],
    every: Millis,
    from: Millis,
    until: Millis,
) -> Vec<(Millis, NodeId, Msg)> {
    let mut names = all.to_vec();
    names.sort();
    let mut out = Vec::new();
    for (k, shop) in names.iter().enumerate() {
        let mut at = from + every * k as u64 / names.len().max(1) as u64;
        let mut id = READ_IDS;
        while at < until {
            let r = super::kv::Kv::Read {
                id,
                key: k as i64 + 1,
            };
            out.push((at, shop.clone(), Msg::Kv(r)));
            at += every;
            id += 1;
        }
    }
    out
}

/// The first read's number: reads and writes at one shop never share one.
pub const READ_IDS: i64 = 100_001;

/// §7.6: the shops at the world lab's distances, etcd's timings, the
/// leader in London. A customer writes at each shop every second from
/// t=3.000 to t=20.000 and reads every second, half a second after.
pub fn read_cost(seed: &str, rates: &Rates) -> Vec<String> {
    let wan = match &rates.wan {
        Some(w) => w.clone(),
        None => match Wan::parse(WORLD_RTT, &PLACES, JITTER) {
            Ok(w) => w,
            Err(e) => return vec![format!("scenario read-cost: {e}")],
        },
    };
    let r = Rates {
        wan: Some(wan),
        ..rates.clone()
    };
    let mut all = Vec::new();
    for reads in [Reads::Ledger, Reads::Index, LEASED] {
        let timing = Timing::ETCD;
        let live = Liveness::BOTH;
        let mut sim =
            three_reading(seed, &r, timing, live, reads, Some("ruth"));
        let name = format!("read-cost, {}", reads.name());
        let mut out = head(&name, &sim, timing, &r, live);
        out.push(
            "places: ruth in london, alan in us-east, tom in mumbai; at each \
             shop a write every second from t=3.000 to t=20.000, and a read \
             half a second after each write"
                .into(),
        );
        for (at, shop, msg) in
            super::ledger::writes(&shops(), 1_000, 3_000, 20_000)
        {
            sim.customer(at, &shop, msg);
        }
        for (at, shop, msg) in reads_at(&shops(), 1_000, 3_500, 20_000) {
            sim.customer(at, &shop, msg);
        }
        sim.run(22_000);
        out.push("reads (answers given from t=3.000 on):".into());
        let w = waits_of(&sim.trace, 3_000, 22_000, |id| id >= READ_IDS);
        out.extend(w.into_iter().map(|l| format!("  {l}")));
        out.push("writes:".into());
        let w = waits_of(&sim.trace, 3_000, 22_000, |id| id < READ_IDS);
        out.extend(w.into_iter().map(|l| format!("  {l}")));
        let leaders: Vec<&str> = sim
            .nodes()
            .filter(|(_, n)| n.role() == Role::Leader)
            .map(|(s, _)| s.as_str())
            .collect();
        out.push(format!("leader at the end: {}", leaders.join(", ")));
        out.extend(ledger_tail(&sim));
        out.extend(verdict(&sim));
        all.push(out);
    }
    runs(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict_of(run: &[String]) -> &str {
        run.iter()
            .rev()
            .find(|l| l.starts_with("  verdict: "))
            .map_or("", |l| l.trim())
    }

    #[test]
    fn a_seed_replays_every_chapter_7_scenario() {
        let r = Rates::default();
        for f in [stale_read, lease_drift, read_cost] {
            assert_eq!(f("swaledale", &r), f("swaledale", &r));
        }
    }

    /// ReadIndex and the lease are linearizable for every seed tried;
    /// alone is caught with the book's seed (with another, the run may
    /// happen to read nothing stale); a till past the drift is caught.
    #[test]
    fn only_the_shortcut_and_the_slow_till_read_stale() {
        let r = Rates::default();
        for seed in ["swaledale", "heather", "bilberry", "moss", "slate"] {
            let out = stale_read(seed, &r);
            let mut it = out.split(|l| l.is_empty());
            let alone = it.next().unwrap_or_default();
            if seed == "swaledale" {
                assert!(verdict_of(alone).starts_with("verdict: not"));
            }
            for run in it {
                assert_eq!(verdict_of(run), "verdict: linearizable", "{seed}");
            }
        }
        let out = lease_drift("swaledale", &r);
        assert!(verdict_of(&out).starts_with("verdict: not"));
    }

    /// A property that must always hold: on a network that loses and
    /// copies messages, ReadIndex and lease reads stay linearizable.
    #[test]
    fn readindex_and_leases_survive_a_bad_network() {
        let bad = Rates {
            lose: Some(20),
            duplicate: Some(20),
            delay: Some((20, 200)),
            ..Rates::default()
        };
        for seed in ["swaledale", "heather", "bilberry", "moss", "slate"] {
            let out = stale_read(seed, &bad);
            for run in out.split(|l| l.is_empty()).skip(1) {
                assert!(!verdict_of(run).starts_with("verdict: not"), "{seed}");
            }
            let out = read_cost(seed, &bad);
            for run in out.split(|l| l.is_empty()) {
                assert_eq!(verdict_of(run), "verdict: linearizable", "{seed}");
            }
        }
    }

    #[test]
    fn every_read_cost_run_is_linearizable() {
        let out = read_cost("swaledale", &Rates::default());
        for run in out.split(|l| l.is_empty()) {
            assert_eq!(verdict_of(run), "verdict: linearizable");
        }
    }
}
