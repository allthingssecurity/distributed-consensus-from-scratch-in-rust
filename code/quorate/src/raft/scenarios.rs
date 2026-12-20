//! Chapter 4's scenarios: the three shops elect a book-keeper.
//!
//!   election    no faults: the first election, by hand and by the simulator
//!   split-vote  timeouts drawn 10 ms apart, then 150 ms apart
//!   rejoin      tom cut off for 3 s and back: plain Raft, then PreVote
//!   partial     the leader and one shop cannot reach each other
//!   isolated    the leader cut off from both others
//!   one-way     the leader's heartbeats arrive, one shop's answers do not
//!   far         the shops in London, South Carolina and Mumbai
//!
//! Every election timeout comes from the seed: each shop's node is handed
//! the stream "timeout/NAME" of QUORATE_SEED when it is made.

use super::node::{Liveness, Raft, Role, Timing};
use super::{Msg, Term};
use crate::node::{Millis, NodeId};
use crate::rng::Stream;
use crate::scenario::Rates;
use crate::sim::{Cut, Faults, OneWay, Sim};
use crate::wan::Wan;

/// The three shops, in the book's order.
pub(super) const SHOPS: [&str; 3] = ["ruth", "tom", "alan"];

/// Spread on top of half a measured round trip, percent (`Wan`).
pub const JITTER: u64 = 10;

/// The world lab's round trips (code/lab/world-rtt.tsv), for `far`.
pub(super) const WORLD_RTT: &str = include_str!("../../../lab/world-rtt.tsv");

pub(super) fn shops() -> Vec<NodeId> {
    SHOPS.map(String::from).to_vec()
}

/// A network that loses nothing, each message taking 60 ms.
pub(super) fn calm(rates: &Rates) -> Faults {
    rates.over(Faults::none(60))
}

/// Three Raft shops in the simulator. `ledgers` gives a shop a ledger
/// (the term of each line) and a starting term; the others start empty,
/// in term 0.
pub(super) fn three(
    seed: &str,
    rates: &Rates,
    faults: Faults,
    mut timing: Timing,
    liveness: Liveness,
    ledgers: &[(&str, &[Term], Term)],
) -> Sim<Raft> {
    timing.election = rates.timeout.unwrap_or(timing.election);
    let mut sim = Sim::new(seed, faults);
    if let Some(wan) = &rates.wan {
        sim.set_wan(wan.clone());
    }
    for shop in SHOPS {
        let rng = Stream::new(seed, &format!("timeout/{shop}"));
        let mut node = Raft::new(shop, &shops(), timing, liveness, rng);
        if let Some((_, log, term)) = ledgers.iter().find(|l| l.0 == shop) {
            node = node.with_ledger(log, *term);
        }
        sim.add(shop, node);
    }
    sim.hide_timers();
    sim.hide_messages(Msg::is_heartbeat);
    sim
}

/// The first lines of a run: its name, seed, faults and settings.
pub(super) fn head(
    name: &str,
    sim: &Sim<Raft>,
    timing: Timing,
    rates: &Rates,
    liveness: Liveness,
) -> Vec<String> {
    let (lo, hi) = rates.timeout.unwrap_or(timing.election);
    vec![
        format!("scenario {name}: {}", sim.describe()),
        format!(
            "{}; election timeouts {lo}..{hi} ms; heartbeat every {} ms \
             (heartbeats and their replies are not shown)",
            liveness.name(),
            timing.heartbeat
        ),
    ]
}

/// One trace line's time, shop and words.
pub(super) fn parts(line: &str) -> Option<(&str, &str, &str)> {
    let rest = line.strip_prefix("t=")?;
    let (t, rest) = rest.split_once(' ')?;
    let rest = rest.trim_start();
    let (who, what) = rest.split_once(' ')?;
    Some((t, who, what.trim_start()))
}

/// What a run came to: every leader elected, how many times a shop
/// stood, the highest term, and who leads at the end.
fn summary(sim: &Sim<Raft>) -> Vec<String> {
    let mut out = Vec::new();
    let mut leaders = 0;
    let mut stood = 0;
    let mut asked = 0;
    for line in &sim.trace {
        let Some((t, who, what)) = parts(line) else {
            continue;
        };
        if what.starts_with("leader in term ") {
            leaders += 1;
            let term = what.split(' ').nth(3).unwrap_or("?");
            out.push(format!("  {who} leader in term {term} at t={t}"));
        }
        if what.contains(": candidate in term ") {
            stood += 1;
        }
        if what.contains(": pre-candidate for term ") {
            asked += 1;
        }
    }
    let top = sim.nodes().map(|(_, n)| n.term()).max().unwrap_or(0);
    let now: Vec<&str> = sim
        .nodes()
        .filter(|(name, n)| n.role() == Role::Leader && !sim.is_down(name))
        .map(|(name, _)| name.as_str())
        .collect();
    let down: Vec<&str> = sim
        .nodes()
        .filter(|(name, _)| sim.is_down(name))
        .map(|(name, _)| name.as_str())
        .collect();
    let mut head = vec![format!(
        "{leaders} leader(s) elected; a shop stood {stood} time(s); \
         {asked} pre-vote round(s); highest term {top}"
    )];
    let mut end = match now.as_slice() {
        [] => "no shop is leader at the end".to_string(),
        [one] => format!("{one} is leader at the end"),
        many => format!(
            "{} shops are leader at the end: {}",
            many.len(),
            many.join(", ")
        ),
    };
    if !down.is_empty() {
        end +=
            &format!(" ({} crashed, and counts for nothing)", down.join(", "));
    }
    head.push(end);
    head.append(&mut out);
    head
}

/// The whole of a run: settings, trace, each shop's state, the summary.
pub(super) fn report(
    mut out: Vec<String>,
    sim: &mut Sim<Raft>,
    until: Millis,
) -> Vec<String> {
    sim.run(until);
    out.append(&mut sim.trace.clone());
    out.append(&mut sim.finish());
    out.append(&mut summary(sim));
    out
}

/// The leader after `warm` ms, and the other two shops in book order.
pub(super) fn roles(
    sim: &mut Sim<Raft>,
    warm: Millis,
) -> Option<(NodeId, NodeId, NodeId)> {
    sim.run(warm);
    let leader = sim
        .nodes()
        .find(|(_, n)| n.role() == Role::Leader)
        .map(|(name, _)| name.clone())?;
    // tom is the shop the network fails first, unless tom leads
    let mut rest: Vec<NodeId> = ["tom", "alan", "ruth"]
        .iter()
        .map(|s| s.to_string())
        .filter(|s| *s != leader)
        .collect();
    let second = rest.pop()?;
    let first = rest.pop()?;
    Some((leader, first, second))
}

fn both_ways(
    sim: &mut Sim<Raft>,
    a: &str,
    b: &str,
    start: Millis,
    until: Millis,
) {
    for (from, to) in [(a, b), (b, a)] {
        sim.cut_one_way(OneWay {
            from: from.into(),
            to: to.into(),
            start,
            until,
        });
    }
}

/// Two runs, one after the other, with a blank line between.
pub(super) fn runs(parts: Vec<Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    for p in parts {
        if !out.is_empty() {
            out.push(String::new());
        }
        out.extend(p);
    }
    out
}

/// §4.2 and §4.4: no faults, every message 60 ms; who stands first?
pub fn election(seed: &str, rates: &Rates) -> Vec<String> {
    let timing = Timing::PAPER;
    let live = Liveness::PLAIN;
    let mut sim = three(seed, rates, calm(rates), timing, live, &[]);
    let out = head("election", &sim, timing, rates, live);
    report(out, &mut sim, 1_000)
}

/// §4.5: timeouts drawn within 10 ms of each other, then within 150 ms.
pub fn split_vote(seed: &str, rates: &Rates) -> Vec<String> {
    let mut all = Vec::new();
    for (lo, hi) in [(150, 160), (150, 300)] {
        let timing = Timing {
            election: (lo, hi),
            heartbeat: 50,
        };
        let r = Rates {
            timeout: Some(rates.timeout.unwrap_or((lo, hi))),
            ..rates.clone()
        };
        let live = Liveness::PLAIN;
        let mut sim = three(seed, &r, calm(rates), timing, live, &[]);
        let name = format!("split-vote, {lo}..{hi} ms");
        let out = head(&name, &sim, timing, &r, live);
        all.push(report(out, &mut sim, 2_000));
    }
    runs(all)
}

/// Ruth's and Alan's ledgers hold three lines; Tom's shop missed the
/// last two, and is cut off from both from the start until 3.000.
const LEDGERS: [(&str, &[Term], Term); 3] = [
    ("ruth", &[1, 1, 2], 2),
    ("alan", &[1, 1, 2], 2),
    ("tom", &[1], 2),
];

/// §4.3 and §4.6: tom cut off for 3 s, then back; plain, then PreVote.
pub fn rejoin(seed: &str, rates: &Rates) -> Vec<String> {
    let mut all = Vec::new();
    for live in [Liveness::PLAIN, Liveness::PREVOTE] {
        let timing = Timing::PAPER;
        let mut sim = three(seed, rates, calm(rates), timing, live, &LEDGERS);
        sim.cut(Cut {
            side: vec!["tom".into()],
            from: 0,
            until: 3_000,
        });
        let name = format!("rejoin, {}", live.name());
        let out = head(&name, &sim, timing, rates, live);
        all.push(report(out, &mut sim, 5_000));
    }
    runs(all)
}

/// §4.6: from 1.000 to 6.000 the leader and one other shop cannot reach
/// each other; both can still reach the third.
pub fn partial(seed: &str, rates: &Rates) -> Vec<String> {
    let mut all = Vec::new();
    for live in [Liveness::PLAIN, Liveness::PREVOTE] {
        let timing = Timing::PAPER;
        let mut sim = three(seed, rates, calm(rates), timing, live, &[]);
        let name = format!("partial, {}", live.name());
        let mut out = head(&name, &sim, timing, rates, live);
        let Some((leader, far, _)) = roles(&mut sim, 1_000) else {
            out.push("no leader by t=1.000".into());
            all.push(out);
            continue;
        };
        out.push(format!(
            "from t=1.000 to t=6.000 {leader} and {far} cannot reach each other"
        ));
        both_ways(&mut sim, &leader, &far, 1_000, 6_000);
        all.push(report(out, &mut sim, 7_000));
    }
    runs(all)
}

/// §4.7: from 1.000 to 4.000 the leader is cut off from both others.
pub fn isolated(seed: &str, rates: &Rates) -> Vec<String> {
    let mut all = Vec::new();
    for live in [Liveness::PREVOTE, Liveness::BOTH] {
        let timing = Timing::PAPER;
        let mut sim = three(seed, rates, calm(rates), timing, live, &[]);
        let name = format!("isolated, {}", live.name());
        let mut out = head(&name, &sim, timing, rates, live);
        let Some((leader, _, _)) = roles(&mut sim, 1_000) else {
            out.push("no leader by t=1.000".into());
            all.push(out);
            continue;
        };
        out.push(format!(
            "from t=1.000 to t=4.000 {leader} is cut off from both others"
        ));
        sim.cut(Cut {
            side: vec![leader],
            from: 1_000,
            until: 4_000,
        });
        all.push(report(out, &mut sim, 5_000));
    }
    runs(all)
}

/// §4.7: from 1.000 to 6.000 the leader's heartbeats reach one shop but
/// that shop's answers do not reach the leader, and the third shop and the
/// leader cannot reach each other at all.
pub fn one_way(seed: &str, rates: &Rates) -> Vec<String> {
    let mut all = Vec::new();
    for live in [Liveness::PREVOTE, Liveness::BOTH] {
        let timing = Timing::PAPER;
        let mut sim = three(seed, rates, calm(rates), timing, live, &[]);
        let name = format!("one-way, {}", live.name());
        let mut out = head(&name, &sim, timing, rates, live);
        let Some((leader, far, near)) = roles(&mut sim, 1_000) else {
            out.push("no leader by t=1.000".into());
            all.push(out);
            continue;
        };
        out.push(format!(
            "from t=1.000 to t=6.000 {leader} and {far} cannot reach each \
             other, and {near}'s messages to {leader} are lost"
        ));
        both_ways(&mut sim, &leader, &far, 1_000, 6_000);
        sim.cut_one_way(OneWay {
            from: near.clone(),
            to: leader.clone(),
            start: 1_000,
            until: 6_000,
        });
        all.push(report(out, &mut sim, 7_000));
    }
    runs(all)
}

/// The world lab's three places, as `quorate sim --place` names them.
pub const PLACES: [(&str, &str); 3] =
    [("ruth", "london"), ("alan", "us-east"), ("tom", "mumbai")];

/// §4.10: the shops at the world lab's measured distances, first with the
/// paper's 150..300 ms timeouts, then with etcd's 1000..2000 ms. At
/// 3.000 alan's shop in us-east closes, and the two left, London and
/// Mumbai, must elect across a 395 ms round trip.
pub fn far(seed: &str, rates: &Rates) -> Vec<String> {
    let wan = match &rates.wan {
        Some(w) => w.clone(),
        None => match Wan::parse(WORLD_RTT, &PLACES, JITTER) {
            Ok(w) => w,
            Err(e) => return vec![format!("scenario far: {e}")],
        },
    };
    let mut all = Vec::new();
    for timing in [Timing::PAPER, Timing::ETCD] {
        let live = Liveness::BOTH;
        let r = Rates {
            wan: Some(wan.clone()),
            ..rates.clone()
        };
        let mut sim = three(seed, &r, calm(rates), timing, live, &[]);
        let (lo, hi) = r.timeout.unwrap_or(timing.election);
        let mut out =
            head(&format!("far, {lo}..{hi} ms"), &sim, timing, &r, live);
        let mut placed: Vec<String> = Vec::new();
        for shop in SHOPS {
            if let Some(at) = wan.place.get(shop) {
                placed.push(format!("{shop} in {at}"));
            }
        }
        out.push(format!(
            "places: {}; each message takes half the measured round trip, \
             plus up to {}%",
            placed.join(", "),
            wan.jitter
        ));
        let mut pairs = Vec::new();
        for (i, a) in SHOPS.iter().enumerate() {
            for b in &SHOPS[i + 1..] {
                if let Some((lo, hi)) = wan.delay(a, b) {
                    pairs.push(format!("{a}-{b} {lo}..{hi} ms"));
                }
            }
        }
        out.push(format!("one way: {}", pairs.join(", ")));
        out.push("at t=3.000 alan's shop closes (it crashes)".into());
        sim.crash_at(3_000, "alan");
        all.push(report(out, &mut sim, 10_000));
    }
    runs(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const ALL: [fn(&str, &Rates) -> Vec<String>; 7] = [
        election, split_vote, rejoin, partial, isolated, one_way, far,
    ];

    fn has(lines: &[String], want: &str) -> bool {
        lines.iter().any(|l| l == want)
    }

    #[test]
    fn a_seed_replays_every_scenario() {
        let r = Rates::default();
        for f in ALL {
            assert_eq!(f("swaledale", &r), f("swaledale", &r));
        }
        assert_ne!(election("swaledale", &r), election("heather", &r));
    }

    /// Election Safety ([P] Fig. 3): at most one leader in a term, in
    /// every run of every scenario, for several seeds and slow networks.
    #[test]
    fn at_most_one_leader_a_term() {
        let slow = Rates {
            delay: Some((30, 400)),
            ..Rates::default()
        };
        for seed in ["swaledale", "heather", "bilberry", "moss", "slate"] {
            for rates in [Rates::default(), slow.clone()] {
                for f in ALL {
                    let out = f(seed, &rates);
                    for run in out.split(|l| l.is_empty()) {
                        let mut won: BTreeMap<&str, &str> = BTreeMap::new();
                        for line in run {
                            let Some((_, who, what)) = parts(line) else {
                                continue;
                            };
                            let Some(rest) =
                                what.strip_prefix("leader in term ")
                            else {
                                continue;
                            };
                            let term = rest.split(' ').next().unwrap_or("");
                            let before = won.insert(term, who);
                            assert!(
                                before.is_none_or(|b| b == who),
                                "two leaders in term {term}, seed {seed}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_swaledale_runs_the_chapter_quotes() {
        let r = Rates::default();
        let out = election("swaledale", &r);
        assert!(has(
            &out,
            "t=0.281 tom      leader in term 1 with votes from ruth, tom"
        ));
        let out = split_vote("swaledale", &r);
        assert!(has(&out, "no shop is leader at the end"));
        assert!(has(&out, "tom is leader at the end"));
        let out = rejoin("swaledale", &r);
        assert!(out.iter().any(|l| {
            // chapter 5: the leader's blank line is line 4, of term 3
            l.contains("refused tom's vote: its last line (4, term 3)")
        }));
        let out = far("swaledale", &r);
        assert!(has(
            &out,
            "no shop is leader at the end (alan crashed, and counts for nothing)"
        ));
        assert!(has(
            &out,
            "ruth is leader at the end (alan crashed, and counts for nothing)"
        ));
    }

    #[test]
    fn prevote_keeps_a_cut_off_shop_from_raising_terms() {
        let r = Rates::default();
        let out = partial("swaledale", &r);
        let mut runs = out.split(|l| l.is_empty());
        let plain = runs.next().unwrap_or_default();
        let pre = runs.next().unwrap_or_default();
        let leaders = |run: &[String]| {
            run.iter()
                .filter(|l| {
                    l.contains(" leader in term ") && l.starts_with("t=")
                })
                .count()
        };
        // from chapter 5 the leaders' blank lines leave the cut-off
        // shop's ledger behind, so fewer of its elections succeed than in
        // chapter 4, but still more than with PreVote
        assert!(leaders(plain) > leaders(pre));
        assert_eq!(leaders(pre), 1);
    }
}
