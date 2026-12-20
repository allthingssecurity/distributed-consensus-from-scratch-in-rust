//! Chapter 9: chapter 8's hunt, for EPaxos* on the five shops.
//!
//!   quorate hunt --protocol epaxos --seeds 1..1000
//!   quorate hunt --protocol epaxos --seed 17 [--keep 2,5] [--trace A..B]
//!   quorate hunt --protocol epaxos ... --plant agree-anyway
//!   quorate hunt --protocol epaxos ... --plant no-validation
//!
//! The same schedules as chapter 8 (`hunt::schedule_for`), drawn for five
//! shops: lost, copied and slow messages, crashes and restarts from the
//! disk, a shop cut off, one-way cuts, clocks that drift. The same
//! customers (`hunt::customers_for`): 80 requests on two keys, so most of
//! them conflict. After t=6.000 the network is calm and every crashed
//! shop but one starts again; the run ends at t=12.000.
//!
//! Leaderless agreement has its own rules (the paper's Invariants 1 and 2,
//! and its Consistency property), checked at the end of each run:
//!   agreement        no command is committed at two shops with different
//!                    contents or dependencies
//!   visibility       of two conflicting committed commands, one is among
//!                    the other's dependencies
//!   same order       every two shops execute conflicting commands in the
//!                    same order
//!   linearizability  chapter 7's checker on what the customers were told
//!   liveness         by the end, every command committed at any shop is
//!                    executed at every running shop, and every request a
//!                    running shop took after the faults is answered
//!
//! Two planted bugs live in the hunt's wrapper round the shop, never in
//! the node: `agree-anyway`, a shop's PreAcceptOK repeats the leader's
//! dependencies instead of adding its own; `no-validation`, a shop's
//! ValidateOK never names a command against, so a recovery keeps a
//! command that may have taken the fast path with its first dependencies
//! (the paper's Example 6 shows why that breaks visibility).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::epaxos::{Cmd, EPaxos, Msg, Phase, Timing, key_of};
use super::{Id, SHOPS, shops};
use crate::clock::TillClock;
use crate::hunt::{
    CALM, FAULTS_END, Fault, REQUESTS, customers_for, in_window, range,
    schedule_for,
};
use crate::linearize;
use crate::node::{Effect, Input, Millis, Node};
use crate::raft::kv;
use crate::rng::Stream;
use crate::sim::{Cut, Faults, OneWay, Sim, secs};

/// The run ends here.
pub const END: Millis = 12_000;
/// The search's patience on one key's history (chapter 7's checker).
const MOST: u64 = 100_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plant {
    AgreeAnyway,
    NoValidation,
}

impl Plant {
    pub fn parse(s: &str) -> Result<Plant, String> {
        match s {
            "agree-anyway" => Ok(Plant::AgreeAnyway),
            "no-validation" => Ok(Plant::NoValidation),
            _ => Err(format!("--plant {s}: agree-anyway or no-validation")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Plant::AgreeAnyway => "agree-anyway",
            Plant::NoValidation => "no-validation",
        }
    }
}

/// The hunt's shop: EPaxos*, and the planted bug if any.
pub struct Shop {
    pub node: EPaxos,
    plant: Option<Plant>,
    /// agree-anyway: the dependencies each PreAccept came with
    sent: BTreeMap<Id, BTreeSet<Id>>,
}

impl Shop {
    pub fn new(node: EPaxos, plant: Option<Plant>) -> Shop {
        Shop {
            node,
            plant,
            sent: BTreeMap::new(),
        }
    }
}

impl Node for Shop {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        if let Input::Message {
            msg: Msg::PreAccept { id, deps, .. },
            ..
        } = &input
        {
            self.sent.insert(id.clone(), deps.clone());
        }
        let out = self.node.handle(now, input);
        let Some(plant) = self.plant else { return out };
        out.into_iter()
            .map(|e| match (plant, e) {
                (
                    Plant::AgreeAnyway,
                    Effect::Send {
                        to,
                        msg: Msg::PreAcceptOk { id, deps },
                    },
                ) => {
                    let deps = self.sent.get(&id).cloned().unwrap_or(deps);
                    Effect::Send {
                        to,
                        msg: Msg::PreAcceptOk { id, deps },
                    }
                }
                (
                    Plant::NoValidation,
                    Effect::Send {
                        to,
                        msg: Msg::ValidateOk { b, id, .. },
                    },
                ) => Effect::Send {
                    to,
                    msg: Msg::ValidateOk {
                        b,
                        id,
                        against: Vec::new(),
                    },
                },
                (_, e) => e,
            })
            .collect()
    }

    fn status(&self) -> String {
        self.node.status()
    }

    fn restart(&mut self, disk: &str) -> Result<(), String> {
        self.sent.clear();
        self.node.restart(disk)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    Agreement,
    Visibility,
    SameOrder,
    Linearizability,
    Liveness,
}

impl Rule {
    pub const ALL: [Rule; 5] = [
        Rule::Agreement,
        Rule::Visibility,
        Rule::SameOrder,
        Rule::Linearizability,
        Rule::Liveness,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Rule::Agreement => "agreement",
            Rule::Visibility => "visibility",
            Rule::SameOrder => "same order",
            Rule::Linearizability => "linearizability",
            Rule::Liveness => "liveness",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Broken {
    pub rule: Rule,
    pub what: String,
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} broken: {}", self.rule.name(), self.what)
    }
}

#[derive(Default)]
pub struct Setup {
    pub plant: Option<Plant>,
    pub trace: Option<(Millis, Millis)>,
}

pub struct Outcome {
    pub broken: Option<Broken>,
    pub events: u64,
    pub trace: Vec<String>,
    /// fast and slow paths taken, recoveries started
    pub fast: u64,
    pub slow: u64,
}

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
    for s in SHOPS {
        let rng = Stream::new(seed, &format!("recover/{s}"));
        let node = EPaxos::new(s, &shops(), Timing::NEAR, rng);
        sim.add(
            s,
            Shop {
                node,
                plant: setup.plant,
                sent: BTreeMap::new(),
            },
        );
    }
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
    for (at, shop, req) in customers_for(seed, &SHOPS) {
        sim.customer(at, &shop, Msg::Kv(req));
    }
    sim
}

/// The rules, on the shops as they are at the end.
fn check(sim: &Sim<Shop>) -> Option<Broken> {
    let broken = |rule, what| Some(Broken { rule, what });
    // agreement: the first shop's commit of each command, and every other
    let mut first: BTreeMap<Id, (String, Option<Cmd>, BTreeSet<Id>)> =
        BTreeMap::new();
    for (name, shop) in sim.nodes() {
        for (id, x) in shop.node.commands() {
            if x.phase != Phase::Committed {
                continue;
            }
            match first.get(id) {
                None => {
                    first.insert(
                        id.clone(),
                        (name.clone(), x.cmd.clone(), x.dep.clone()),
                    );
                }
                Some((other, cmd, dep)) if *cmd != x.cmd || *dep != x.dep => {
                    let show = |c: &Option<Cmd>| {
                        c.as_ref().map_or("nothing".into(), |c| c.to_string())
                    };
                    return broken(
                        Rule::Agreement,
                        format!(
                            "{other} committed {id} as {}, deps {}; {name} as \
                             {}, deps {}",
                            show(cmd),
                            super::set(dep),
                            show(&x.cmd),
                            super::set(&x.dep)
                        ),
                    );
                }
                _ => {}
            }
        }
    }
    // visibility: every two conflicting commands, committed with a request
    let real: Vec<(&Id, i64, &BTreeSet<Id>)> = first
        .iter()
        .filter_map(|(id, (_, cmd, dep))| match cmd {
            Some(Cmd::Kv(k)) => super::key(k).map(|key| (id, key, dep)),
            _ => None,
        })
        .collect();
    for (i, (a, ka, da)) in real.iter().enumerate() {
        for (b, kb, db) in &real[i + 1..] {
            if ka == kb && !da.contains(*b) && !db.contains(*a) {
                return broken(
                    Rule::Visibility,
                    format!(
                        "{a} and {b} both write or read key {ka}, and neither \
                         is among the other's deps"
                    ),
                );
            }
        }
    }
    // same order: for each key, two shops' orders of the commands both ran
    // each shop's order: (command, key, when it ran)
    type Order = Vec<(Id, i64, Millis)>;
    let orders: Vec<(String, Order)> = sim
        .nodes()
        .map(|(name, shop)| {
            let o = shop
                .node
                .order()
                .iter()
                .filter_map(|(id, at)| {
                    let x = shop.node.commands().get(id)?;
                    Some((id.clone(), key_of(x)?, *at))
                })
                .collect();
            (name.clone(), o)
        })
        .collect();
    for (i, (sa, oa)) in orders.iter().enumerate() {
        for (sb, ob) in &orders[i + 1..] {
            let pos: BTreeMap<&Id, usize> = ob
                .iter()
                .enumerate()
                .map(|(k, (id, _, _))| (id, k))
                .collect();
            // the last command of each key seen at `sa`, with its place at `sb`
            let mut last: BTreeMap<i64, (&Id, usize)> = BTreeMap::new();
            for (id, key, at) in oa {
                let Some(&p) = pos.get(id) else { continue };
                if let Some((prev, q)) = last.get(key)
                    && *q > p
                {
                    return broken(
                        Rule::SameOrder,
                        format!(
                            "{sa} ran {prev} before {id} (key {key}), {sb} \
                             the other way; {sa} ran {id} at t={}",
                            secs(*at)
                        ),
                    );
                }
                last.insert(*key, (id, p));
            }
        }
    }
    None
}

/// Liveness at the end: every command committed anywhere is executed at
/// every running shop; every request taken after the faults answered.
fn live(sim: &Sim<Shop>) -> Option<Broken> {
    let mut committed: BTreeSet<&Id> = BTreeSet::new();
    for (_, shop) in sim.nodes() {
        for (id, x) in shop.node.commands() {
            if x.phase == Phase::Committed {
                committed.insert(id);
            }
        }
    }
    for (name, shop) in sim.nodes() {
        if sim.is_down(name) {
            continue;
        }
        if let Some(id) = committed.iter().find(|id| !shop.node.is_executed(id))
        {
            let cmds = shop.node.commands();
            let how = match cmds.get(*id) {
                Some(x) => {
                    // the first dependency not yet executed, and its phase
                    let d = x.dep.iter().find(|d| !shop.node.is_executed(d));
                    match d {
                        Some(d) => format!(
                            "{} there; it waits for {d}, {} there",
                            x.phase.name(),
                            cmds.get(d).map_or("unknown", |y| y.phase.name())
                        ),
                        None => format!("{} there", x.phase.name()),
                    }
                }
                None => "unknown there".to_string(),
            };
            return Some(Broken {
                rule: Rule::Liveness,
                what: format!(
                    "{id} is committed, but at t={} {name} has not executed \
                     it ({how})",
                    secs(END)
                ),
            });
        }
    }
    // requests taken at a running shop after the faults
    let mut open: BTreeMap<(String, i64), Millis> = BTreeMap::new();
    for s in &sim.counter {
        let Msg::Kv(k) = &s.msg else { continue };
        if s.asked {
            if s.at >= FAULTS_END
                && !sim.is_down(&s.node)
                && let Some(id) = kv::request_id(k)
            {
                open.insert((s.node.clone(), id), s.at);
            }
        } else if let Some(id) = kv::answers(k) {
            open.remove(&(s.node.clone(), id));
        }
    }
    if let Some(((shop, id), at)) = open.into_iter().next() {
        return Some(Broken {
            rule: Rule::Liveness,
            what: format!(
                "{shop}'s request {id}, taken at t={}, has no answer by t={}",
                secs(at),
                secs(END)
            ),
        });
    }
    None
}

pub fn run(seed: &str, faults: &[Fault], setup: &Setup) -> Outcome {
    let mut sim = build(seed, faults, setup);
    let mut events = 0u64;
    while sim.next(FAULTS_END) {
        events += 1;
    }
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
    for s in SHOPS {
        if sim.is_down(s) && gone.as_deref() != Some(s) {
            sim.restart_at(FAULTS_END, s, true);
        }
    }
    while sim.next(END) {
        events += 1;
    }
    let mut broken = check(&sim);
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
                    what: format!(
                        "{how} key {key}'s history ({} operations)",
                        v.ops
                    ),
                });
                break;
            }
        }
    }
    if broken.is_none() {
        broken = live(&sim);
    }
    let (fast, slow) = sim.nodes().fold((0, 0), |(f, s), (_, n)| {
        let (a, b) = n.node.paths();
        (f + a, s + b)
    });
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
        fast,
        slow,
    }
}

/// Drop one fault at a time, last first, keeping each drop after which
/// the same rule still breaks; again until no drop helps.
fn shrink(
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
            if run(seed, &these, setup)
                .broken
                .is_some_and(|b| b.rule == rule)
            {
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
        "5 shops ({}), EPaxos*, recovery after {}..{} ms, {REQUESTS} \
         customer requests on 2 keys; faults until t={}, then calm until t={}",
        SHOPS.join(" "),
        Timing::NEAR.patience,
        2 * Timing::NEAR.patience,
        secs(FAULTS_END),
        secs(END)
    );
    match setup.plant {
        Some(Plant::AgreeAnyway) => {
            s += "; planted bug: a PreAcceptOK repeats the leader's deps"
        }
        Some(Plant::NoValidation) => {
            s += "; planted bug: a ValidateOK names no command against"
        }
        None => {}
    }
    s
}

#[derive(Default)]
struct Args {
    seeds: Option<(u64, u64)>,
    seed: Option<String>,
    keep: Option<Vec<usize>>,
    setup: Setup,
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
            _ => return Err(format!("unknown argument {w:?}")),
        }
    }
    if out.seeds.is_some() == out.seed.is_some() {
        return Err("say --seeds FROM..TO or --seed SEED".into());
    }
    Ok(out)
}

fn sweep(from: u64, to: u64, setup: &Setup) {
    println!("hunting seeds {from} to {to}: {}", setup_line(setup));
    let mut by_rule: BTreeMap<Rule, Vec<u64>> = BTreeMap::new();
    let (mut events, mut fast, mut slow) = (0u64, 0u64, 0u64);
    for n in from..=to {
        let seed = n.to_string();
        let out = run(&seed, &schedule_for(&seed, &SHOPS), setup);
        events += out.events;
        fast += out.fast;
        slow += out.slow;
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
    println!(
        "commands committed by their own leader: {fast} on the fast path, {slow} on the slow path"
    );
    for rule in Rule::ALL {
        let seeds = by_rule.get(&rule).map_or(&[][..], Vec::as_slice);
        let first = match seeds.first() {
            Some(s) => format!(" (first: seed {s})"),
            None => String::new(),
        };
        println!("  {:<16} {}{first}", rule.name(), seeds.len());
    }
}

fn one(seed: &str, args: &Args) {
    let all = schedule_for(seed, &SHOPS);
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
    println!(
        "{} events; {} fast path(s), {} slow path(s)",
        out.events, out.fast, out.slow
    );
    let Some(b) = out.broken else {
        println!("every rule held");
        return;
    };
    println!("{b}");
    if args.setup.trace.is_some() {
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
        "replay: cargo run -q --release -- hunt --protocol epaxos --seed {seed} --keep {}{plant}",
        if list.is_empty() {
            "''".to_string()
        } else {
            list.join(",")
        }
    );
}

pub fn main(args: &[String]) -> Result<(), String> {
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
    fn a_seed_runs_the_same_twice() {
        let s = Setup::default();
        let a = run("17", &schedule_for("17", &SHOPS), &s);
        let b = run("17", &schedule_for("17", &SHOPS), &s);
        assert_eq!(a.events, b.events);
        assert_eq!(a.broken.map(|b| b.what), b.broken.map(|b| b.what));
    }

    #[test]
    fn three_shops_draw_chapter_8_s_schedules() {
        for seed in ["1", "228", "5576"] {
            assert_eq!(
                schedule_for(seed, &crate::hunt::SHOPS),
                crate::hunt::schedule(seed)
            );
        }
    }

    #[test]
    fn the_rules_hold_on_a_calm_run() {
        let out = run("3", &[], &Setup::default());
        assert!(out.broken.is_none(), "{:?}", out.broken.map(|b| b.what));
    }

    #[test]
    fn agree_anyway_is_caught() {
        let s = Setup {
            plant: Some(Plant::AgreeAnyway),
            trace: None,
        };
        let caught =
            (1..=20).any(|n| run(&n.to_string(), &[], &s).broken.is_some());
        assert!(caught);
    }
}
