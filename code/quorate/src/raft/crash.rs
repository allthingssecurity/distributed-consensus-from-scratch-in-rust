//! Chapter 6's scenarios: floods, photocopies and a new shop.
//!
//!   forgot-vote  alan votes, crashes and restarts before a second
//!                candidate asks: with nothing on his disk, then with his
//!                disk
//!   flood        alan's process stops in the middle of the day's writes
//!                and starts again from his disk
//!   stock-take   snapshots every 10 lines; alan is away for 3 s and comes
//!                back to a ledger whose early lines are thrown away
//!   jess-joins   jess joins as a learner, catches up, becomes a voter;
//!                a second change while the first is waiting is refused
//!   two-changes  four shops, two changes in two terms: the ledgers the
//!                2014 rules allowed, then the same shops with the 2015 rule
//!
//! Every election timeout comes from the seed, as in chapters 4 and 5,
//! except in forgot-vote, which sets them by hand.

use super::ledger::run_until;
use super::node::{Liveness, Raft, Role, Timing};
use super::scenarios::{head, parts, report, roles, runs};
use super::{Change, Entry, Msg, Shops, Term, kv::Kv};
use crate::node::{Millis, NodeId};
use crate::rng::Stream;
use crate::scenario::Rates;
use crate::sim::{Cut, Faults, Sim, secs};

/// The four shops from chapter 6 on, in the book's order.
const FOUR: [&str; 4] = ["ruth", "tom", "alan", "jess"];

fn names(list: &[&str]) -> Vec<NodeId> {
    list.iter().map(|s| s.to_string()).collect()
}

/// One shop's node, its election timeouts from the seed.
fn shop(
    seed: &str,
    me: &str,
    all: &[&str],
    timing: Timing,
    live: Liveness,
) -> Raft {
    let rng = Stream::new(seed, &format!("timeout/{me}"));
    Raft::new(me, &names(all), timing, live, rng)
}

fn sim_of(seed: &str, faults: Faults) -> Sim<Raft> {
    let mut sim = Sim::new(seed, faults);
    sim.hide_timers();
    sim.hide_messages(Msg::is_heartbeat);
    sim
}

/// What a line says, in words.
fn says(e: &Entry) -> String {
    match (&e.cmd, &e.shops) {
        (Some(c), _) => format!("t{} {}", e.term, c.req),
        (None, Some(s)) => format!("t{} shops {s}", e.term),
        (None, None) => format!("t{} blank", e.term),
    }
}

/// Each shop's ledger, one line a row: "  ruth: 1 t1 blank | 2 t1 write key 1 = 5".
fn ledger_rows(sim: &Sim<Raft>, shops: &[&str]) -> Vec<String> {
    let mut out = vec!["each shop's ledger at the end:".to_string()];
    for s in shops {
        let Some(n) = sim.node(s) else { continue };
        let mut cells = Vec::new();
        if n.snapshot_index() > 0 {
            cells.push(format!("snapshot to {}", n.snapshot_index()));
        }
        for i in n.snapshot_index() + 1..=n.last_index() {
            if let Some(e) = n.line(i) {
                cells.push(format!("{i} {}", says(e)));
            }
        }
        out.push(format!(
            "  {s:<5} {} (commit {})",
            cells.join(" | "),
            n.commit_index()
        ));
    }
    out
}

/// Key `key` on every shop: "key 1: ruth 5, tom 7, alan 5".
fn key_row(sim: &Sim<Raft>, shops: &[&str], key: i64) -> String {
    let cells: Vec<String> = shops
        .iter()
        .filter_map(|s| sim.node(s).map(|n| (s, n.value(key))))
        .map(|(s, v)| match v {
            Some(v) => format!("{s} {v}"),
            None => format!("{s} none"),
        })
        .collect();
    format!("key {key}: {}", cells.join(", "))
}

/// The leaders a trace elected, with their terms: "ruth (term 1)".
fn leaders(trace: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for line in trace {
        let Some((t, who, what)) = parts(line) else {
            continue;
        };
        if let Some(rest) = what.strip_prefix("leader in term ") {
            let term = rest.split(' ').next().unwrap_or("?");
            out.push(format!("{who} in term {term} at t={t}"));
        }
    }
    out
}

/// A disk's records, indented, for the trace's end.
fn disk_rows(sim: &Sim<Raft>, shop: &str) -> Vec<String> {
    let mut out = vec![format!("{shop}'s disk at the end ({shop}.wal):")];
    for r in sim.disk(shop).lines() {
        out.push(format!("  {r}"));
    }
    out
}

/// §6.1: the vote that was not written down. Timeouts are set by hand so
/// that ruth stands at 0.300 and tom at 0.330, both in term 1; alan, who
/// waits longest, gets ruth's request first. He votes for her, crashes at
/// 0.370 and starts again at 0.380, before tom's request reaches him. Two
/// customers write key 1 once a leader could have answered them.
pub fn forgot_vote(seed: &str, rates: &Rates) -> Vec<String> {
    let mut all = Vec::new();
    for keep in [false, true] {
        let faults = rates.over(Faults::none(60));
        let mut sim = sim_of(seed, faults);
        let live = Liveness::PLAIN;
        for (s, ms) in [("ruth", 300), ("tom", 330), ("alan", 1_000)] {
            let timing = Timing {
                election: (ms, ms),
                heartbeat: 50,
            };
            sim.add(s, shop(seed, s, &["ruth", "tom", "alan"], timing, live));
        }
        let how = match keep {
            false => "with nothing on its disk (chapter 5's quorate)",
            true => "reading its disk",
        };
        let mut out = vec![
            format!(
                "scenario forgot-vote, alan restarts {how}: {}",
                sim.describe()
            ),
            "plain Raft; election timeouts set by hand: ruth 300 ms, tom 330 \
             ms, alan 1000 ms; heartbeat every 50 ms (heartbeats and their \
             replies are not shown)"
                .into(),
            "alan crashes at t=0.370 and restarts at t=0.380; customers: at \
             t=0.430 at ruth, write key 1 = 5; at t=0.460 at tom, write key \
             1 = 7"
                .into(),
        ];
        if keep {
            sim.show_disk("alan");
        }
        sim.crash_at(370, "alan");
        sim.restart_at(380, "alan", keep);
        let five = Kv::Write {
            id: 1,
            key: 1,
            value: 5,
        };
        let seven = Kv::Write {
            id: 1,
            key: 1,
            value: 7,
        };
        sim.customer(430, "ruth", Msg::Kv(five));
        sim.customer(460, "tom", Msg::Kv(seven));
        sim.run(1_500);
        out.append(&mut sim.trace.clone());
        let won = leaders(&sim.trace);
        out.push(format!(
            "{} leader(s) elected: {}",
            won.len(),
            won.join("; ")
        ));
        out.extend(ledger_rows(&sim, &["ruth", "tom", "alan"]));
        out.push(key_row(&sim, &["ruth", "tom", "alan"], 1));
        all.push(out);
    }
    runs(all)
}

/// A customer at every shop writes every 100 ms from t=1.000 (`writes`):
/// shop k writes key k.
fn day_of_writes(
    sim: &mut Sim<Raft>,
    shops: &[&str],
    from: Millis,
    until: Millis,
) {
    let all = names(shops);
    for (at, s, m) in super::ledger::writes(&all, 100, from, until) {
        sim.customer(at, &s, m);
    }
}

/// §6.2: alan's shop floods. His process stops at 1.550, in the middle
/// of the day's writes, and starts again at 2.300 from his disk; the
/// leader's AppendEntries fill in what he missed.
pub fn flood(seed: &str, rates: &Rates) -> Vec<String> {
    let timing = Timing::PAPER;
    let live = Liveness::BOTH;
    let mut sim = sim_of(seed, rates.over(Faults::none(60)));
    let three = ["ruth", "tom", "alan"];
    for s in three {
        sim.add(s, shop(seed, s, &three, timing, live).with_per_append(4));
    }
    let mut out = head("flood", &sim, timing, rates, live);
    out.push(
        "customers write at each shop every 100 ms from t=1.000 to t=3.000 \
         (shop k writes key k); alan's process stops at t=1.550 and starts \
         again at t=2.300 from his disk; at most 4 lines an AppendEntries"
            .into(),
    );
    day_of_writes(&mut sim, &three, 1_000, 3_000);
    sim.crash_at(1_550, "alan");
    sim.run(2_299);
    let at_crash = sim.disk("alan").to_string();
    sim.restart_at(2_300, "alan", true);
    let mut out = report(out, &mut sim, 4_000);
    out.push("alan's disk when it stopped (alan.wal), every record:".into());
    for r in at_crash.lines() {
        out.push(format!("  {r}"));
    }
    out.push(key_row(&sim, &three, 1));
    out.push(key_row(&sim, &three, 2));
    out.push(key_row(&sim, &three, 3));
    out
}

/// §6.3: the stock-take sheet. Every shop takes a snapshot each time 10
/// more lines are applied. Alan is away from t=1.200 to t=4.200 (his
/// process stopped, his disk kept); by then the leader's ledger starts
/// after its last snapshot, and alan gets the snapshot.
pub fn stock_take(seed: &str, rates: &Rates) -> Vec<String> {
    let timing = Timing::PAPER;
    let live = Liveness::BOTH;
    let mut sim = sim_of(seed, rates.over(Faults::none(60)));
    let three = ["ruth", "tom", "alan"];
    for s in three {
        let n = shop(seed, s, &three, timing, live).with_snapshots(10);
        sim.add(s, n.with_per_append(4));
    }
    let mut out = head("stock-take", &sim, timing, rates, live);
    out.push(
        "a snapshot each time 10 more lines are applied; customers write \
         at each shop every 100 ms from t=1.000 to t=4.000 (shop k writes \
         key k); alan stops at t=1.200 and starts again at t=4.200 from \
         his disk"
            .into(),
    );
    day_of_writes(&mut sim, &three, 1_000, 4_000);
    sim.crash_at(1_200, "alan");
    sim.restart_at(4_200, "alan", true);
    let mut out = report(out, &mut sim, 5_000);
    out.extend(disk_rows(&sim, "alan"));
    out.push(key_row(&sim, &three, 1));
    out.push(key_row(&sim, &three, 2));
    out.push(key_row(&sim, &three, 3));
    out
}

/// §6.4 and §6.5: jess joins. She starts knowing only the three shops,
/// and so never stands. Once a leader is elected, customers write at the
/// three shops; then whoever runs the co-operative asks the leader: at
/// t=2.000 jess joins as a learner; 10 ms later jess becomes a voter
/// (refused: one change at a time); as soon as the first change is
/// committed, again (refused: she has not caught up); as soon as she has
/// caught up, again (done). From then on a line needs 3 of 4 shops.
pub fn jess_joins(seed: &str, rates: &Rates) -> Vec<String> {
    let timing = Timing::PAPER;
    let live = Liveness::BOTH;
    let mut sim = sim_of(seed, rates.over(Faults::none(60)));
    let three = ["ruth", "tom", "alan"];
    for s in FOUR {
        sim.add(s, shop(seed, s, &three, timing, live).with_snapshots(10));
    }
    let mut out = head("jess-joins", &sim, timing, rates, live);
    out.push(
        "jess starts knowing ruth, tom and alan, and is not one of them; a \
         snapshot each time 10 more lines are applied; customers write at \
         ruth, tom and alan every 100 ms from t=1.000 to t=3.000"
            .into(),
    );
    let Some((leader, _, _)) = roles(&mut sim, 1_000) else {
        out.push("no leader by t=1.000".into());
        return out;
    };
    day_of_writes(&mut sim, &three, 1_000, 3_000);
    let jess = || "jess".to_string();
    let ask = |sim: &mut Sim<Raft>, at: Millis, c: Change| {
        sim.customer(at, &leader, Msg::Change(c));
    };
    ask(&mut sim, 2_000, Change::Join(jess()));
    ask(&mut sim, 2_010, Change::Promote(jess()));
    let lead = leader.clone();
    let joined = move |s: &Sim<Raft>| {
        s.node(&lead).is_some_and(|n| {
            n.shops().learns("jess")
                && n.commit_index()
                    >= n.last_index().min(n.commit_index().max(1))
                && {
                    let at = (1..=n.last_index()).rev().find(|i| {
                        n.line(*i).is_some_and(|e| e.shops.is_some())
                    });
                    at.is_some_and(|i| i <= n.commit_index())
                }
        })
    };
    let Some(t1) = run_until(&mut sim, 3_000, joined) else {
        out.push("jess's first change was not committed by t=3.000".into());
        return out;
    };
    ask(&mut sim, t1 + 1, Change::Promote(jess()));
    let lead = leader.clone();
    let caught_up = move |s: &Sim<Raft>| {
        s.node(&lead)
            .is_some_and(|n| n.match_of("jess") >= n.commit_index())
    };
    let Some(t2) = run_until(&mut sim, 3_000, caught_up) else {
        out.push("jess did not catch up by t=3.000".into());
        return out;
    };
    ask(&mut sim, t2 + 1, Change::Promote(jess()));
    out.push(format!(
        "asked of {leader}: at t=2.000 jess joins as a learner; at t=2.010, \
         at t={} (once the first change is committed) and at t={} (once \
         jess holds every committed line) jess becomes a voter",
        secs(t1 + 1),
        secs(t2 + 1)
    ));
    let mut out = report(out, &mut sim, 3_500);
    out.push(key_row(&sim, &FOUR, 1));
    out.push(key_row(&sim, &FOUR, 2));
    out.push(key_row(&sim, &FOUR, 3));
    out
}

/// The four shops of `two-changes`: everyone starts with all four as
/// voters; `start` gives a shop its lines and term.
fn four(
    seed: &str,
    live: Liveness,
    start: &[(&str, Vec<Entry>, Term, Option<&str>)],
    slow: &[&str],
) -> Sim<Raft> {
    let mut sim = sim_of(seed, Faults::none(60));
    for s in FOUR {
        let mut timing = Timing::PAPER;
        if slow.contains(&s) {
            timing.election = (1_000, 2_000);
        }
        let mut n = shop(seed, s, &FOUR, timing, live);
        if let Some((_, lines, term, vote)) = start.iter().find(|x| x.0 == s) {
            n = n.with_lines(lines, *term).with_commit(1);
            if let Some(v) = vote {
                n = n.with_vote(v);
            }
        }
        sim.add(s, n);
    }
    sim
}

fn shops_line(term: Term, voters: &[&str]) -> Entry {
    Entry {
        term,
        cmd: None,
        shops: Some(Shops::of(&names(voters))),
    }
}

/// The 2015 bug ([T] §4.1 before the fix; raft-dev, 10 July 2015).
/// Four shops. In term 1 ruth led and wrote "alan leaves" (shops ruth tom
/// jess), copied to nobody. In term 2 jess led with tom's and alan's
/// votes and wrote "tom leaves" (shops ruth alan jess) at once, before her
/// blank line was committed: the 2014 rules allowed it, and it committed
/// on jess and alan, 2 of her new 3. Then the network splits: ruth and
/// tom on one side, alan and jess on the other. The second run starts
/// before jess's change, with the 2015 rule.
pub fn two_changes(seed: &str, rates: &Rates) -> Vec<String> {
    let _ = rates;
    let live = Liveness::PLAIN;
    let blank = Entry::blank;
    let without_alan = || shops_line(1, &["ruth", "tom", "jess"]);
    let customers = |sim: &mut Sim<Raft>, at: Millis| {
        let five = Kv::Write {
            id: 1,
            key: 1,
            value: 5,
        };
        let seven = Kv::Write {
            id: 1,
            key: 2,
            value: 7,
        };
        sim.customer(at, "ruth", Msg::Kv(five));
        sim.customer(at, "jess", Msg::Kv(seven));
    };
    let end = |sim: &Sim<Raft>, out: &mut Vec<String>| {
        let won = leaders(&sim.trace);
        out.push(format!(
            "{} leader(s) elected: {}",
            won.len(),
            won.join("; ")
        ));
        out.extend(ledger_rows(sim, &FOUR));
        out.push(key_row(sim, &FOUR, 1));
        out.push(key_row(sim, &FOUR, 2));
    };

    // run 1: the ledgers the 2014 rules allowed
    let without_tom = || Entry {
        term: 2,
        cmd: None,
        shops: Some(Shops::of(&names(&["ruth", "alan", "jess"]))),
    };
    let jess_side = vec![blank(1), blank(2), without_tom()];
    let start = [
        ("ruth", vec![blank(1), without_alan()], 2, None),
        ("tom", vec![blank(1)], 2, Some("jess")),
        ("alan", jess_side.clone(), 2, Some("jess")),
        ("jess", jess_side, 2, Some("jess")),
    ];
    let mut sim = four(seed, live, &start, &[]);
    let mut one = vec![
        format!("scenario two-changes, the ledgers the 2014 rules allowed: {}", sim.describe()),
        format!("{}; election timeouts 150..300 ms; heartbeat every 50 ms (heartbeats and their replies are not shown)", live.name()),
        "at the start, all in term 2, line 1 committed everywhere: ruth 1 t1 blank | 2 t1 shops ruth tom jess; tom 1 t1 blank; alan and jess 1 t1 blank | 2 t2 blank | 3 t2 shops ruth alan jess, committed on alan and jess".into(),
        "ruth and tom are cut off from alan and jess from t=0.000 to t=2.000; customers at t=1.000: at ruth, write key 1 = 5; at jess, write key 2 = 7".into(),
    ];
    sim.cut(Cut {
        side: names(&["ruth", "tom"]),
        from: 0,
        until: 2_000,
    });
    customers(&mut sim, 1_000);
    sim.run(3_000);
    one.append(&mut sim.trace.clone());
    end(&sim, &mut one);

    // run 2: the 2015 rule. Jess's change waits for her blank line.
    let start = [
        ("ruth", vec![blank(1), without_alan()], 1, None),
        ("tom", vec![blank(1)], 1, None),
        ("alan", vec![blank(1)], 1, None),
        ("jess", vec![blank(1)], 1, None),
    ];
    let mut sim = four(seed, live, &start, &["tom", "alan"]);
    let mut two = vec![
        format!("scenario two-changes, the 2015 rule: {}", sim.describe()),
        format!("{}; election timeouts 150..300 ms for ruth and jess, 1000..2000 ms for tom and alan (so that jess stands first); heartbeat every 50 ms (heartbeats and their replies are not shown)", live.name()),
        "at the start, all in term 1, line 1 committed everywhere: ruth 1 t1 blank | 2 t1 shops ruth tom jess; tom, alan and jess 1 t1 blank".into(),
    ];
    sim.cut(Cut {
        side: names(&["ruth"]),
        from: 0,
        until: Millis::MAX,
    });
    let led = |s: &Sim<Raft>| {
        s.node("jess").is_some_and(|n| n.role() == Role::Leader)
    };
    let Some(t) = run_until(&mut sim, 2_000, led) else {
        two.push("jess was not elected".into());
        two.append(&mut sim.trace.clone());
        return runs(vec![one, two]);
    };
    sim.customer(t + 1, "jess", Msg::Change(Change::Leave("tom".into())));
    sim.customer(t + 300, "jess", Msg::Change(Change::Leave("tom".into())));
    let done =
        |s: &Sim<Raft>| s.node("jess").is_some_and(|n| n.commit_index() >= 3);
    let Some(d) = run_until(&mut sim, t + 2_000, done) else {
        two.push("the change was not committed".into());
        two.append(&mut sim.trace.clone());
        return runs(vec![one, two]);
    };
    sim.heal();
    sim.cut(Cut {
        side: names(&["ruth", "tom"]),
        from: d + 1,
        until: d + 2_000,
    });
    customers(&mut sim, d + 1_000);
    two.push(format!(
        "ruth is cut off from t=0.000; asked of jess: tom leaves, at t={} and at t={}; \
         from t={} to t={} ruth and tom are cut off from alan and jess; customers at t={}: at ruth, write key 1 = 5; at jess, write key 2 = 7",
        secs(t + 1),
        secs(t + 300),
        secs(d + 1),
        secs(d + 2_000),
        secs(d + 1_000)
    ));
    sim.run(d + 3_000);
    two.append(&mut sim.trace.clone());
    end(&sim, &mut two);
    runs(vec![one, two])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each run's leaders as (term, shop), one list a run (runs are
    /// separated by a blank line).
    fn leaders_by_run(lines: &[String]) -> Vec<Vec<(String, String)>> {
        let mut out = vec![Vec::new()];
        for l in lines {
            if l.is_empty() {
                out.push(Vec::new());
                continue;
            }
            let Some((_, who, what)) = parts(l) else {
                continue;
            };
            if let Some(rest) = what.strip_prefix("leader in term ") {
                let term = rest.split(' ').next().unwrap_or("").to_string();
                if let Some(run) = out.last_mut() {
                    run.push((term, who.to_string()));
                }
            }
        }
        out
    }

    fn one_a_term(run: &[(String, String)]) -> bool {
        let mut seen = std::collections::BTreeMap::new();
        run.iter().all(|(t, w)| {
            seen.insert(t.clone(), w.clone()).is_none_or(|x| x == *w)
        })
    }

    #[test]
    fn a_seed_replays_every_chapter_6_scenario() {
        let r = Rates::default();
        for run in [forgot_vote, flood, stock_take, jess_joins, two_changes] {
            assert_eq!(run("swaledale", &r), run("swaledale", &r));
        }
    }

    #[test]
    fn a_forgotten_vote_makes_two_leaders_and_the_disk_one() {
        let out = forgot_vote("swaledale", &Rates::default());
        let runs = leaders_by_run(&out);
        assert!(!one_a_term(&runs[0]));
        assert!(one_a_term(&runs[1]));
        assert!(out.iter().any(|l| l == "key 1: ruth 5, tom 7, alan 5"));
        assert!(out.iter().any(|l| l == "key 1: ruth 5, tom 5, alan 5"));
    }

    #[test]
    fn with_a_disk_every_shop_ends_with_the_same_store() {
        let r = Rates::default();
        for (run, n) in [
            (flood as fn(&str, &Rates) -> Vec<String>, 3),
            (stock_take, 3),
            (jess_joins, 4),
        ] {
            let out = run("swaledale", &r);
            assert!(leaders_by_run(&out).iter().all(|l| one_a_term(l)));
            for key in 1..=3 {
                let row = out
                    .iter()
                    .find(|l| l.starts_with(&format!("key {key}: ")))
                    .unwrap();
                let values: std::collections::BTreeSet<&str> = row
                    .split(", ")
                    .map(|c| c.rsplit(' ').next().unwrap_or(""))
                    .collect();
                assert_eq!(values.len(), 1, "{row}");
                assert_eq!(row.matches(", ").count() + 1, n);
            }
        }
    }

    #[test]
    fn the_2015_rule_keeps_one_leader_a_term() {
        let out = two_changes("swaledale", &Rates::default());
        let runs = leaders_by_run(&out);
        assert!(!runs[1].is_empty() && one_a_term(&runs[1]));
        assert!(out.iter().any(|l| l.ends_with(
            "refused \"tom leaves\": no line of term 2 is committed yet"
        )));
    }
}
