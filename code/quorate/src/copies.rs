//! Chapter 3's scenarios: copies of the shops' data with no agreement.
//!
//!   gossip          slips spread by gossip, tom cut off for a while
//!   counter         a grow-only counter merged under the same faults
//!   returned-sack   a customer hands back a sack: the counter refuses -1
//!   quorum          R and W: a count that misses a sale, and one that meets it
//!   sunday          two sales at once, merged by last-writer-wins
//!   naive-store     the naive key-value store, whole and cut, as a grid

use crate::clock::{TillClock, clock_time};
use crate::crdt::{self, Counter};
use crate::gossip::{self, Gossip};
use crate::naive::{self, NaiveStore};
use crate::node::{Millis, Node, NodeId};
use crate::register::{self, Register};
use crate::scenario::{
    PATIENCE, Rates, TEN_41, TILLS, UNTIL, WEEK, rate, till_clock,
};
use crate::sim::{Cut, Faults, Sim};

/// The three shops, in the book's order.
const SHOPS: [&str; 3] = ["ruth", "tom", "alan"];

/// Milliseconds between gossip rounds, in the simulator and under
/// Maelstrom alike.
pub const EVERY: Millis = 100;

fn shops() -> Vec<NodeId> {
    SHOPS.map(String::from).to_vec()
}

/// Saturday's network from chapter 1: a fifth of messages lost, a tenth
/// copied, each taking 20 to 300 ms.
fn dale(rates: &Rates) -> Faults {
    rates.over(Faults {
        lose: 20,
        duplicate: 10,
        delay: (20, 300),
        crash: 0,
        crash_within: 0,
    })
}

/// Run until `done` holds after an event, or until `until`: the time it
/// first held, if it did.
fn run_until<N: Node>(
    sim: &mut Sim<N>,
    until: Millis,
    done: impl Fn(&Sim<N>) -> bool,
) -> Option<Millis> {
    for t in 0..=until {
        sim.run(t);
        if done(sim) {
            return Some(t);
        }
    }
    None
}

/// The trace so far, then each shop's state.
fn trace_and_end<N: Node>(head: String, sim: &mut Sim<N>) -> Vec<String> {
    let mut out = vec![head];
    out.append(&mut sim.trace.clone());
    out.append(&mut sim.finish());
    out
}

/// Every shop's slips: Tom's farm shop is cut off from 0.000 to 1.500.
pub fn gossip(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = Sim::new(seed, dale(rates));
    for shop in SHOPS {
        sim.add(shop, Gossip::new(shop, &shops(), EVERY));
    }
    sim.hide_timers();
    sim.cut(Cut {
        side: vec!["tom".into()],
        from: 0,
        until: 1_500,
    });
    let slips = [(0, "ruth"), (100, "tom"), (200, "alan"), (400, "ruth")];
    for (k, (at, shop)) in slips.iter().enumerate() {
        let slip = k as i64 + 1;
        let msg = gossip::Msg::Broadcast { id: slip, slip };
        sim.customer(*at, shop, msg);
    }
    let all = slips.len();
    let held = |s: &Sim<Gossip>| {
        SHOPS
            .iter()
            .all(|n| s.node(n).is_some_and(|g| g.slips().len() == all))
    };
    let when = run_until(&mut sim, UNTIL, held);
    let head = format!("scenario gossip: {}", sim.describe());
    let mut out = trace_and_end(head, &mut sim);
    out.push(match when {
        Some(t) => format!(
            "every shop holds all {all} slips from t={}",
            crate::sim::secs(t)
        ),
        None => format!("not every shop holds all {all} slips"),
    });
    out
}

/// Sacks sold this week, counted at every shop; Alan's shop is cut off
/// from 0.000 to 1.000.
pub fn counter(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = Sim::new(seed, dale(rates));
    for shop in SHOPS {
        sim.add(shop, Counter::new(shop, &shops(), EVERY));
    }
    sim.hide_timers();
    sim.cut(Cut {
        side: vec!["alan".into()],
        from: 0,
        until: 1_000,
    });
    let sales = [(0, "ruth", 1), (50, "tom", 2), (100, "alan", 1)];
    let more = [(300, "ruth", 2), (400, "tom", 1)];
    let mut total = 0;
    for (k, (at, shop, n)) in sales.iter().chain(&more).enumerate() {
        let add = crdt::Msg::Add {
            id: k as i64 + 1,
            delta: *n,
        };
        sim.customer(*at, shop, add);
        total += *n as u64;
    }
    let same = |s: &Sim<Counter>| {
        SHOPS
            .iter()
            .all(|n| s.node(n).is_some_and(|c| c.counter().value() == total))
    };
    let when = run_until(&mut sim, UNTIL, same);
    let head = format!("scenario counter: {}", sim.describe());
    let mut out = trace_and_end(head, &mut sim);
    out.push(match when {
        Some(t) => format!(
            "every copy says {total} sacks sold from t={}",
            crate::sim::secs(t)
        ),
        None => format!("not every copy says {total}"),
    });
    out
}

/// A customer hands a sack back at Ruth's shop: an add of -1.
pub fn returned_sack(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = Sim::new(seed, rates.over(Faults::none(60)));
    for shop in SHOPS {
        sim.add(shop, Counter::new(shop, &shops(), EVERY));
    }
    sim.hide_timers();
    sim.customer(0, "ruth", crdt::Msg::Add { id: 1, delta: 2 });
    sim.customer(50, "ruth", crdt::Msg::Add { id: 2, delta: -1 });
    sim.run(60);
    let head = format!("scenario returned-sack: {}", sim.describe());
    trace_and_end(head, &mut sim)
}

/// The register's shops: every copy starts at 5 sacks.
fn registers(seed: &str, faults: Faults, rw: (usize, usize)) -> Sim<Register> {
    let mut sim = Sim::new(seed, faults);
    for shop in SHOPS {
        sim.add(shop, Register::new(shop, &SHOPS, 5, rw, PATIENCE));
    }
    sim
}

/// What the run's customers were sold, and what the copies say.
fn sold_line(sim: &Sim<Register>, sacks: i64) -> String {
    let sold: i64 = sim.nodes().map(|(_, r)| r.sold()).sum();
    let copies: Vec<String> = sim
        .nodes()
        .map(|(n, r)| format!("{n} {}", r.count()))
        .collect();
    format!(
        "customers bought {sold} of {sacks} sacks: {} left; the copies say {}",
        sacks - sold,
        copies.join(", ")
    )
}

/// Ruth sells 1 sack at 0.000 while Alan's shop is cut off; at 0.200 a
/// customer asks Alan's shop how many are left. Three runs: R = 1 and
/// W = 1, then R = 2 and W = 2, then R = 2 and W = 2 with Ruth's shop cut
/// off instead.
pub fn quorum(seed: &str, rates: &Rates) -> Vec<String> {
    let mut out = Vec::new();
    let runs = [("R=1 W=1", (1, 1), "alan"), ("R=2 W=2", (2, 2), "alan")];
    let ruth_alone = [("R=2 W=2, ruth cut off", (2, 2), "ruth")];
    for (name, rw, cut) in runs.iter().chain(&ruth_alone) {
        let mut sim = registers(seed, rates.over(Faults::none(60)), *rw);
        // every till keeps time, so the stamps read as times of day
        for shop in SHOPS {
            sim.set_clock(shop, TillClock::exact(TEN_41));
        }
        sim.cut(Cut {
            side: vec![cut.to_string()],
            from: 0,
            until: if *cut == "alan" { 150 } else { 1_000 },
        });
        sim.customer(0, "ruth", register::Msg::Sell(1));
        if *cut == "alan" {
            sim.customer(200, "alan", register::Msg::Count);
        }
        sim.run(UNTIL);
        let head = format!("scenario quorum, {name}: {}", sim.describe());
        out.append(&mut trace_and_end(head, &mut sim));
        out.push(sold_line(&sim, 5));
        out.push(String::new());
    }
    out.pop();
    out
}

/// Sunday's reconciliation: Ruth sells 2 sacks at 0.100 and Tom 1 at
/// 0.110, from the same count of 5, before either hears of the other.
/// The tills' clocks are chapter 2's: Ruth's fast, Tom's slow.
pub fn sunday(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = registers(seed, rates.over(Faults::none(60)), (2, 2));
    for (shop, gain) in TILLS {
        sim.set_clock(shop, till_clock(gain, -WEEK));
    }
    sim.customer(100, "ruth", register::Msg::Sell(2));
    sim.customer(110, "tom", register::Msg::Sell(1));
    sim.customer(1_000, "alan", register::Msg::Count);
    let mut out = vec![
        format!("scenario sunday: {}", sim.describe()),
        format!(
            "till clocks at t=0 (true time {}), last set right 168 hours \
             before:",
            clock_time(TEN_41)
        ),
    ];
    for (shop, gain) in TILLS {
        let reads = clock_time(sim.reading(shop));
        out.push(format!("  {shop:<8} {:<22} reads {reads}", rate(gain)));
    }
    sim.run(UNTIL);
    out.append(&mut sim.trace.clone());
    out.append(&mut sim.finish());
    out.push(sold_line(&sim, 5));
    out
}

/// The naive store's operations, at the times they happen.
fn naive_ops() -> Vec<(Millis, &'static str, naive::Msg)> {
    use naive::Msg::{Cas, Read, Write};
    vec![
        (
            0,
            "ruth",
            Write {
                id: 1,
                key: 1,
                value: 5,
            },
        ),
        (
            300,
            "ruth",
            Cas {
                id: 2,
                key: 1,
                from: 5,
                to: 4,
            },
        ),
        (400, "tom", Read { id: 3, key: 1 }),
        (
            500,
            "tom",
            Cas {
                id: 4,
                key: 1,
                from: 5,
                to: 4,
            },
        ),
    ]
}

/// Ruth's shop sets key 1 (the flour) to 5 sacks, sells one with a
/// compare-and-set, then Tom's shop reads it and sells one too. Twice:
/// with the network whole, and with Ruth's shop cut off from 0.200.
pub fn naive_store(seed: &str, rates: &Rates) -> Vec<String> {
    let mut out = Vec::new();
    for cut in [false, true] {
        let mut sim = Sim::new(seed, rates.over(Faults::none(60)));
        for shop in SHOPS {
            sim.add(shop, NaiveStore::new(shop, &shops()));
        }
        if cut {
            let side = vec!["ruth".to_string()];
            sim.cut(Cut {
                side,
                from: 200,
                until: UNTIL,
            });
        }
        let ops = naive_ops();
        for (at, shop, msg) in &ops {
            sim.customer(*at, shop, msg.clone());
        }
        // each shop's copy of key 1 just before the next operation
        let mut grid: Vec<Vec<String>> = vec![Vec::new(); SHOPS.len()];
        for k in 0..ops.len() {
            let next = ops.get(k + 1).map_or(1_000, |o| o.0);
            sim.run(next - 1);
            for (row, shop) in SHOPS.iter().enumerate() {
                let v = sim.node(shop).and_then(|s| s.get(1));
                grid[row].push(v.map_or("-".into(), |v| v.to_string()));
            }
        }
        let name = if cut {
            "ruth cut off from t=0.200"
        } else {
            "whole"
        };
        out.push(format!("scenario naive-store, {name}: {}", sim.describe()));
        out.append(&mut sim.trace.clone());
        let mut steps = Vec::new();
        for (k, (_, shop, msg)) in ops.iter().enumerate() {
            steps.push(format!("{} {shop}: {msg}", k + 1));
        }
        out.push(format!("steps: {}", steps.join("; ")));
        let mut row = format!("{:<14}", "copy of key 1");
        for k in 1..=ops.len() {
            row += &format!("  after {k}");
        }
        out.push(row);
        for (r, shop) in SHOPS.iter().enumerate() {
            let mut row = format!("{shop:<14}");
            for v in &grid[r] {
                row += &format!("  {v:>7}");
            }
            out.push(row);
        }
        out.push(String::new());
    }
    out.pop();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(lines: &[String], want: &str) -> bool {
        lines.iter().any(|l| l == want)
    }

    #[test]
    fn gossip_reaches_every_shop_once_the_cut_heals() {
        let out = gossip("swaledale", &Rates::default());
        let last = out.last().cloned().unwrap_or_default();
        assert!(last.starts_with("every shop holds all 4 slips from t=1."));
        for shop in ["ruth", "tom", "alan"] {
            let want = format!("  {shop:<8} holds 4 slips: 1, 2, 3, 4");
            assert!(has(&out, &want), "{want:?} in {out:#?}");
        }
    }

    #[test]
    fn the_counter_agrees_whatever_was_lost_or_copied() {
        let out = counter("swaledale", &Rates::default());
        let last = out.last().cloned().unwrap_or_default();
        assert!(last.starts_with("every copy says 7 sacks sold"), "{last}");
        assert!(out.iter().any(|l| l.ends_with(" duplicated")));
        assert!(out.iter().any(|l| l.ends_with(" lost")));
    }

    #[test]
    fn a_returned_sack_is_refused() {
        let out = returned_sack("swaledale", &Rates::default());
        assert!(has(
            &out,
            "t=0.050 ruth     refused add -1: the count only grows"
        ));
        assert!(has(&out, "  ruth     [ruth 2, tom 0, alan 0] = 2"));
    }

    #[test]
    fn quorums_that_overlap_meet_the_sale() {
        let out = quorum("swaledale", &Rates::default());
        let runs: Vec<&[String]> = out.split(|l| l.is_empty()).collect();
        assert_eq!(runs.len(), 3);
        assert!(has(runs[0], "t=0.200 alan     to customer: 5 left"));
        assert!(has(runs[1], "t=0.320 alan     to customer: 4 left"));
        assert!(has(
            runs[2],
            "t=0.300 ruth     to customer: sorry, 1 of 2 shops answered"
        ));
    }

    #[test]
    fn sunday_loses_toms_sale() {
        let out = sunday("swaledale", &Rates::default());
        let last = out.last().cloned().unwrap_or_default();
        assert_eq!(
            last,
            "customers bought 3 of 5 sacks: 2 left; the copies say \
             alan 3, ruth 3, tom 3"
        );
        assert!(has(&out, "t=1.120 alan     to customer: 3 left"));
    }

    #[test]
    fn the_naive_store_is_right_whole_and_wrong_cut() {
        let out = naive_store("swaledale", &Rates::default());
        let runs: Vec<&[String]> = out.split(|l| l.is_empty()).collect();
        assert!(has(runs[0], "t=0.400 tom      to customer: it is 4"));
        assert!(has(runs[1], "t=0.400 tom      to customer: it is 5"));
        assert!(has(runs[1], "t=0.500 tom      to customer: done"));
    }
}
