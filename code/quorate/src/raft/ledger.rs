//! Chapter 5's scenarios: the ledger.
//!
//!   append      no faults: customers at the leader and at both followers
//!   repair      tom's ledger holds two lines of a term nobody else has;
//!               the new leader's AppendEntries is refused, then repairs it
//!   figure-8    the Raft paper's Figure 8 on three shops: ruth cut off
//!               before her term-4 line reaches tom, then after
//!   far-writes  the shops in London, us-east and Mumbai; a customer
//!               writes at each shop every second; London is cut off
//!
//! Every election timeout comes from the seed, as in chapter 4.

use super::node::{Liveness, Raft, Role, Timing};
use super::scenarios::{
    JITTER, PLACES, SHOPS, WORLD_RTT, calm, head, parts, report, roles, runs,
    shops, three,
};
use super::{Msg, Term, kv::Kv};
use crate::node::{Millis, NodeId};
use crate::rng::Stream;
use crate::scenario::Rates;
use crate::sim::{Cut, Faults, OneWay, Sim, secs};
use crate::wan::Wan;

/// The shops' ledgers as rows (STYLE.md): each cell a line's term, the
/// commit index at the end of the row.
pub fn ledgers(sim: &Sim<Raft>) -> Vec<String> {
    let longest = sim.nodes().map(|(_, n)| n.log_terms().len()).max();
    let longest = longest.unwrap_or(0);
    let mut top = format!("{:<14}", "        line");
    for i in 1..=longest {
        top += &format!("{i:>2}   ");
    }
    let mut out = vec![top.trim_end().to_string()];
    for shop in SHOPS {
        let Some(n) = sim.node(shop) else { continue };
        let mut row = format!("{shop:<14}");
        let terms = n.log_terms();
        for i in 0..longest {
            let cell = terms.get(i).map_or(String::new(), |t| format!("t{t}"));
            row += &format!("{cell:<5}");
        }
        row += &format!("  commit {}", n.commit_index());
        out.push(row);
    }
    out
}

/// Run the simulator a millisecond at a time until `done` says yes, or
/// until `limit`; the time it said yes.
pub(super) fn run_until(
    sim: &mut Sim<Raft>,
    limit: Millis,
    done: impl Fn(&Sim<Raft>) -> bool,
) -> Option<Millis> {
    let mut t = sim.now;
    while t < limit {
        t += 1;
        sim.run(t);
        if done(sim) {
            return Some(t);
        }
    }
    None
}

fn terms(sim: &Sim<Raft>, shop: &str) -> Vec<Term> {
    sim.node(shop).map(|n| n.log_terms()).unwrap_or_default()
}

/// §5.2 and §5.6: no faults. Once a leader is elected, a customer writes
/// at the leader, a second asks a follower to change the value, and a
/// third reads it at the other follower.
pub fn append(seed: &str, rates: &Rates) -> Vec<String> {
    let timing = Timing::PAPER;
    let live = Liveness::PLAIN;
    let mut sim = three(seed, rates, calm(rates), timing, live, &[]);
    let mut out = head("append", &sim, timing, rates, live);
    let Some((leader, first, second)) = roles(&mut sim, 1_000) else {
        out.push("no leader by t=1.000".into());
        return out;
    };
    out.push(format!(
        "customers: at t=1.000 at {leader}, write key 1 = 5; at t=1.300 at \
         {first}, set key 1 to 4 if it is 5; at t=1.600 at {second}, read \
         key 1"
    ));
    let write = Kv::Write {
        id: 1,
        key: 1,
        value: 5,
    };
    let cas = Kv::Cas {
        id: 2,
        key: 1,
        from: 5,
        to: 4,
    };
    let read = Kv::Read { id: 3, key: 1 };
    sim.customer(1_000, &leader, Msg::Kv(write));
    sim.customer(1_300, &first, Msg::Kv(cas));
    sim.customer(1_600, &second, Msg::Kv(read));
    let mut out = report(out, &mut sim, 2_000);
    out.extend(ledgers(&sim));
    out
}

/// Ruth's and Alan's ledgers hold three lines, the third from term 2.
/// Tom's holds four, lines 3 and 4 from term 1: written while he led
/// term 1, copied to nobody.
const REPAIR: [(&str, &[Term], Term); 3] = [
    ("ruth", &[1, 1, 2], 2),
    ("alan", &[1, 1, 2], 2),
    ("tom", &[1, 1, 1, 1], 1),
];

/// §5.4: a follower whose ledger disagrees with the new leader's.
pub fn repair(seed: &str, rates: &Rates) -> Vec<String> {
    let timing = Timing::PAPER;
    let live = Liveness::PLAIN;
    let mut sim = three(seed, rates, calm(rates), timing, live, &REPAIR);
    let mut out = head("repair", &sim, timing, rates, live);
    out.push(
        "at the start: ruth t1 t1 t2 and alan t1 t1 t2 in term 2; \
         tom t1 t1 t1 t1 in term 1"
            .into(),
    );
    let mut out = report(out, &mut sim, 1_500);
    out.extend(ledgers(&sim));
    out
}

/// The Raft paper's Figure 8 on three shops. At the start ruth (term 2)
/// holds line 2 from term 2, written while she led term 2; alan (term 3)
/// holds line 2 from term 3, written while he led term 3 with tom's vote;
/// tom (term 3) has line 1 only. Each AppendEntries carries one line.
fn figure_8_shops(seed: &str) -> Sim<Raft> {
    let timing = Timing::PAPER;
    let live = Liveness::PLAIN;
    let mut sim = Sim::new(seed, Faults::none(60));
    for shop in SHOPS {
        let rng = Stream::new(seed, &format!("timeout/{shop}"));
        let node = Raft::new(shop, &shops(), timing, live, rng);
        let node = match shop {
            "ruth" => node.with_ledger(&[1, 2], 2),
            "alan" => node.with_ledger(&[1, 3], 3).with_vote("alan"),
            _ => node.with_ledger(&[1], 3).with_vote("alan"),
        };
        sim.add(shop, node.with_per_append(1));
    }
    sim.hide_timers();
    sim.hide_messages(Msg::is_heartbeat);
    sim
}

/// §5.5: Figure 8, twice. Alan is cut off from the start. Ruth is elected
/// and copies her line 2 to tom. Then, in the first run, ruth's messages
/// to tom are lost from the moment tom has line 2, and ruth is cut off
/// once she hears tom has it; in the second, ruth is cut off once her own
/// term's line 3 is committed. Either way alan's cut heals then.
pub fn figure_8(seed: &str, rates: &Rates) -> Vec<String> {
    let mut all = Vec::new();
    for early in [true, false] {
        let mut sim = figure_8_shops(seed);
        let name = if early {
            "figure-8, ruth cut off before her line 3 reaches tom"
        } else {
            "figure-8, ruth cut off after her line 3 is committed"
        };
        let r = Rates {
            delay: Some((60, 60)),
            ..rates.clone()
        };
        let mut out = head(name, &sim, Timing::PAPER, &r, Liveness::PLAIN);
        out.push(
            "at the start: ruth t1 t2 in term 2; alan t1 t3 in term 3; \
             tom t1 in term 3 (voted for alan); one line per AppendEntries"
                .into(),
        );
        out.push("alan is cut off from both others from t=0.000".into());
        sim.cut(Cut {
            side: vec!["alan".into()],
            from: 0,
            until: Millis::MAX,
        });
        let has_2 = |s: &Sim<Raft>| terms(s, "tom") == [1, 2];
        let Some(got) = run_until(&mut sim, 10_000, has_2) else {
            out.push("tom never got ruth's line 2".into());
            all.push(out);
            continue;
        };
        let leader_term = sim.node("ruth").map_or(0, |n| n.term());
        let mut looked = None;
        let cut_at = if early {
            sim.cut_one_way(OneWay {
                from: "ruth".into(),
                to: "tom".into(),
                start: got + 1,
                until: Millis::MAX,
            });
            let heard = |s: &Sim<Raft>| {
                s.node("ruth").is_some_and(|n| n.match_of("tom") >= 2)
            };
            let t = run_until(&mut sim, got + 1_000, heard);
            looked = t;
            t
        } else {
            let done = |s: &Sim<Raft>| {
                s.node("ruth").is_some_and(|n| n.commit_index() >= 3)
            };
            run_until(&mut sim, got + 1_000, done)
        };
        let Some(cut_at) = cut_at else {
            out.push("ruth never heard back from tom".into());
            all.push(out);
            continue;
        };
        sim.heal();
        let back = cut_at + 3_000;
        sim.cut(Cut {
            side: vec!["ruth".into()],
            from: cut_at + 1,
            until: back,
        });
        if early {
            out.push(format!(
                "from t={}: ruth's messages to tom are lost",
                secs(got + 1)
            ));
        }
        out.push(format!(
            "at t={}: alan's cut ends; from t={} to t={} ruth is cut off \
             from both others",
            secs(cut_at),
            secs(cut_at + 1),
            secs(back)
        ));
        let mut out = report(out, &mut sim, back + 2_000);
        out.extend(ledgers(&sim));
        let line_2: Vec<String> = SHOPS
            .iter()
            .map(|s| {
                let t = terms(&sim, s).get(1).copied().unwrap_or(0);
                format!("{s} t{t}")
            })
            .collect();
        if let Some(t) = looked {
            out.push(format!(
                "a book-keeper that counted copies of any term would have \
                 called line 2 committed at t={} (on ruth and tom, in term \
                 {leader_term})",
                secs(t)
            ));
        }
        out.push(format!("line 2 at the end: {}", line_2.join(", ")));
        all.push(out);
    }
    runs(all)
}

/// The customers' writes for a run on `all` the shops: at each shop, a
/// write every `every` ms from `from` until `until`, the shops a third of
/// `every` apart. Shop k (in name order) writes key k + 1; the value is
/// the request's number at that shop.
pub fn writes(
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
        let mut id = 1;
        while at < until {
            let w = Kv::Write {
                id,
                key: k as i64 + 1,
                value: id,
            };
            out.push((at, shop.clone(), Msg::Kv(w)));
            at += every;
            id += 1;
        }
    }
    out
}

/// Each shop's waits ("answers customer's request N after T ms") in a
/// trace, answered from `from` ms to before `before` ms: the median,
/// fastest and slowest.
pub fn waits(trace: &[String], from: Millis, before: Millis) -> Vec<String> {
    waits_of(trace, from, before, |_| true)
}

/// `waits`, for the requests whose number `which` picks (chapter 7: the
/// reads, or the writes).
pub fn waits_of(
    trace: &[String],
    from: Millis,
    before: Millis,
    which: impl Fn(i64) -> bool,
) -> Vec<String> {
    let mut out = Vec::new();
    for shop in SHOPS {
        let mut ms: Vec<u64> = Vec::new();
        for line in trace {
            let Some((t, who, what)) = parts(line) else {
                continue;
            };
            let at: f64 = t.parse().unwrap_or(f64::MAX);
            let ms_at = at * 1000.0;
            if who != shop || ms_at < from as f64 || ms_at >= before as f64 {
                continue;
            }
            let Some(rest) = what.strip_prefix("answers customer's request ")
            else {
                continue;
            };
            let id = rest.split(' ').next().unwrap_or("");
            if !id.parse().is_ok_and(&which) {
                continue;
            }
            let after = rest.split(" after ").nth(1).unwrap_or("");
            if let Some(n) = after.strip_suffix(" ms")
                && let Ok(n) = n.parse()
            {
                ms.push(n);
            }
        }
        ms.sort_unstable();
        if ms.is_empty() {
            out.push(format!("{shop}: no answers"));
            continue;
        }
        out.push(format!(
            "{shop}: {} answers, median {} ms, fastest {} ms, slowest {} ms",
            ms.len(),
            ms[(ms.len() - 1) / 2],
            ms[0],
            ms[ms.len() - 1]
        ));
    }
    out
}

/// §5.8: the shops at the world lab's measured distances, etcd's timings,
/// ruth's election timeouts half the others' so the leader starts in
/// London. A customer writes at each shop every second from t=3.000;
/// from t=10.000 to t=16.000 ruth is cut off from both others.
pub fn far_writes(seed: &str, rates: &Rates) -> Vec<String> {
    let wan = match &rates.wan {
        Some(w) => w.clone(),
        None => match Wan::parse(WORLD_RTT, &PLACES, JITTER) {
            Ok(w) => w,
            Err(e) => return vec![format!("scenario far-writes: {e}")],
        },
    };
    let timing = Timing::ETCD;
    let live = Liveness::BOTH;
    let r = Rates {
        wan: Some(wan.clone()),
        ..rates.clone()
    };
    let mut sim = Sim::new(seed, calm(rates));
    sim.set_wan(wan.clone());
    for shop in SHOPS {
        let rng = Stream::new(seed, &format!("timeout/{shop}"));
        let mut t = timing;
        t.election = rates.timeout.unwrap_or(t.election);
        if shop == "ruth" {
            t = t.preferred();
        }
        sim.add(shop, Raft::new(shop, &shops(), t, live, rng));
    }
    sim.hide_timers();
    sim.hide_messages(Msg::is_heartbeat);
    let mut out = head("far-writes", &sim, timing, &r, live);
    let p = timing.preferred().election;
    out.push(format!(
        "places: ruth in london, alan in us-east, tom in mumbai; ruth's \
         election timeouts {}..{} ms",
        p.0, p.1
    ));
    out.push(
        "customers: a write at each shop every second from t=3.000 to \
         t=20.000; from t=10.000 to t=16.000 ruth is cut off from both \
         others"
            .into(),
    );
    for (at, shop, msg) in writes(&shops(), 1_000, 3_000, 20_000) {
        sim.customer(at, &shop, msg);
    }
    sim.cut(Cut {
        side: vec!["ruth".into()],
        from: 10_000,
        until: 16_000,
    });
    let mut out = report(out, &mut sim, 22_000);
    out.push("before the cut (answers given before t=10.000):".into());
    let before = waits(&sim.trace, 0, 10_000);
    out.extend(before.into_iter().map(|l| format!("  {l}")));
    out.push("after it (answers given from t=17.000):".into());
    let after = waits(&sim.trace, 17_000, 22_000);
    out.extend(after.into_iter().map(|l| format!("  {l}")));
    out.push(format!("never answered: {}", unanswered(&sim.trace)));
    let leaders: Vec<&str> = sim
        .nodes()
        .filter(|(_, n)| n.role() == Role::Leader)
        .map(|(s, _)| s.as_str())
        .collect();
    out.push(format!("leader at the end: {}", leaders.join(", ")));
    out.extend(ledger_tail(&sim));
    out
}

/// The customers' requests that got no answer, as "SHOP request N".
pub fn unanswered(trace: &[String]) -> String {
    let mut asked: Vec<(String, String)> = Vec::new();
    let mut answered: Vec<(String, String)> = Vec::new();
    for line in trace {
        let Some((_, who, what)) = parts(line) else {
            continue;
        };
        if let Some(rest) = what.strip_prefix("customer: write key ") {
            let id = rest.split(" = ").nth(1).unwrap_or("").to_string();
            asked.push((who.to_string(), id));
        }
        if let Some(rest) = what.strip_prefix("answers customer's request ") {
            let id = rest.split(' ').next().unwrap_or("").to_string();
            answered.push((who.to_string(), id));
        }
    }
    let left: Vec<String> = asked
        .iter()
        .filter(|a| !answered.contains(a))
        .map(|(s, id)| format!("{s} request {id}"))
        .collect();
    if left.is_empty() {
        "none".into()
    } else {
        left.join(", ")
    }
}

/// For a long ledger: each shop's line count, last term and commit index.
pub(super) fn ledger_tail(sim: &Sim<Raft>) -> Vec<String> {
    let mut out = Vec::new();
    for shop in SHOPS {
        let Some(n) = sim.node(shop) else { continue };
        let t = n.log_terms();
        out.push(format!(
            "{shop:<8} {} lines, the last from term {}, commit {}",
            t.len(),
            t.last().copied().unwrap_or(0),
            n.commit_index()
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [fn(&str, &Rates) -> Vec<String>; 4] =
        [append, repair, figure_8, far_writes];

    #[test]
    fn a_seed_replays_every_scenario() {
        let r = Rates::default();
        for f in ALL {
            assert_eq!(f("swaledale", &r), f("swaledale", &r));
        }
    }

    /// Log Matching and State Machine Safety ([P] Fig. 3), checked at the
    /// end of every run: where two shops' commit indexes overlap, their
    /// committed lines have the same terms.
    #[test]
    fn committed_lines_agree() {
        let slow = Rates {
            delay: Some((30, 400)),
            ..Rates::default()
        };
        for seed in ["swaledale", "heather", "bilberry", "moss", "slate"] {
            for rates in [Rates::default(), slow.clone()] {
                for f in [append, repair] {
                    let out = f(seed, &rates);
                    let rows: Vec<&String> = out
                        .iter()
                        .filter(|l| {
                            SHOPS.iter().any(|s| l.starts_with(s))
                                && l.contains("  commit ")
                        })
                        .collect();
                    let cut = |l: &str| -> Vec<String> {
                        let (cells, c) = l.split_once("  commit ").unwrap();
                        let c: usize = c.trim().parse().unwrap();
                        let cells: Vec<String> = cells[14..]
                            .split_whitespace()
                            .map(String::from)
                            .collect();
                        cells[..c.min(cells.len())].to_vec()
                    };
                    for a in &rows {
                        for b in &rows {
                            let (a, b) = (cut(a), cut(b));
                            let n = a.len().min(b.len());
                            assert_eq!(a[..n], b[..n], "seed {seed}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn figure_8_loses_only_what_was_never_committed() {
        for seed in ["swaledale", "heather", "bilberry", "moss", "slate"] {
            let out = figure_8(seed, &Rates::default());
            let text = out.join("\n");
            let (d, e) = text.split_once("\n\n").unwrap();
            // (d): ruth held line 2 back, and alan's line 2 replaced it
            assert!(d.contains("but it is from term 2, not term"), "{d}");
            assert!(d.contains("line 2 at the end: ruth t3, tom t3, alan t3"));
            assert!(!d.contains("commit index 0 -> 2"));
            // (e): line 3, of ruth's term, committed lines 1 to 3 at once
            assert!(e.contains("commit index 0 -> 3"), "{e}");
            assert!(e.contains("line 2 at the end: ruth t2, tom t2, alan t2"));
        }
    }

    #[test]
    fn a_follower_refuses_a_line_that_does_not_match() {
        let out = repair("swaledale", &Rates::default());
        assert!(out.iter().any(|l| {
            l.contains("refused") && l.contains("its line 3 is from term 1")
        }));
        assert!(
            out.iter()
                .any(|l| l.contains("tom") && l.contains("removes"))
        );
    }

    #[test]
    fn writes_are_spread_over_the_shops() {
        let w = writes(&shops(), 1_000, 3_000, 5_000);
        // three shops, two writes each, alan first
        assert_eq!(w.len(), 6);
        assert_eq!(w[0].0, 3_000);
        assert_eq!(w[0].1, "alan");
        assert_eq!(w[2].0, 3_333);
    }
}
