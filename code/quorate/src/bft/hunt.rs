//! Chapter 10: chapter 8's hunt, for PBFT on four shops with a liar.
//!
//!   quorate hunt --protocol pbft --seeds 1..500
//!   quorate hunt --protocol pbft --seed 17 [--keep 2,5] [--trace A..B]
//!   quorate hunt --protocol pbft ... --plant quorum-2f
//!
//! The network's faults come from chapter 8's schedules (`schedule_for`,
//! drawn for four shops): lost, copied and slow messages, a shop cut off,
//! one-way cuts. No shop crashes and no clock drifts: the one fault PBFT
//! is built for here is f = 1 shop that lies, and that is Gary. The seed
//! draws the view (so Gary is the primary in about one seed in four) and
//! how Gary lies (`Lies`), all until t=6.000; then the network is calm,
//! Gary keeps to the rules, and the run ends at t=12.000.
//!
//! The rules, checked at the end of each run:
//!   agreement  no two correct shops wrote different requests on the same
//!              ledger line
//!   liveness   every count a correct shop's customer gave after t=6.000
//!              is on every correct shop's ledger by the end
//!
//! The planted bug lives in the hunt's wrapper round the shop, never in
//! the node: `quorum-2f`, a shop takes 2f matching prepares or commits for
//! a quorum, not 2f + 1. The wrapper makes the missing one up, in the
//! name of a shop that did not send it; it can, because a tag made with a
//! pair's key could have come from either shop of the pair.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::auth::Keys;
use super::liar::{Liar, Lies, Shop};
use super::pbft::{Body, Msg, Pbft, Req, SHOPS, disagreements, shops};
use crate::hunt::{CALM, FAULTS_END, Fault, in_window, range, schedule_for};
use crate::node::{Effect, Input, Millis, Node};
use crate::rng::Stream;
use crate::sim::{Cut, Faults, OneWay, Sim, secs};

/// The run ends here.
pub const END: Millis = 12_000;
/// The customers' counts in a run.
pub const COUNTS: u64 = 40;
const ITEMS: [&str; 3] = ["flour", "oats", "eggs"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plant {
    Quorum2f,
}

impl Plant {
    pub fn parse(s: &str) -> Result<Plant, String> {
        match s {
            "quorum-2f" => Ok(Plant::Quorum2f),
            _ => Err(format!("--plant {s}: quorum-2f")),
        }
    }

    pub fn name(self) -> &'static str {
        "quorum-2f"
    }
}

/// The network faults of the seed's schedule: chapter 8's, without
/// crashes and clock drift.
pub fn network(seed: &str) -> Vec<Fault> {
    schedule_for(seed, &SHOPS)
        .into_iter()
        .filter(|f| !matches!(f, Fault::Crash { .. } | Fault::Drift { .. }))
        .collect()
}

/// The seed's view and Gary's lies, each kind from its own draws.
pub fn lies_for(seed: &str) -> (u64, Lies) {
    let mut v = Stream::new(seed, "hunt/view");
    let view = v.below(4);
    let mut r = Stream::new(seed, "hunt/liar");
    let mut lies = Lies {
        until: FAULTS_END,
        ..Lies::default()
    };
    for s in ["ruth", "alan", "jess"] {
        let tell = r.chance(30);
        let by = r.between(1, 5) as i64;
        let again = r.chance(20);
        let retouch = r.chance(20);
        if tell {
            lies.tell.insert(s.into(), by);
        }
        if again {
            lies.again.insert(s.into());
        }
        if retouch {
            lies.retouch.insert(s.into());
        }
    }
    lies.silent_pct = r.between(0, 20);
    lies.fiddle_pct = r.between(0, 20);
    lies.retouch_pct = r.between(0, 10);
    lies.again_pct = r.between(0, 10);
    (view, lies)
}

fn describe(lies: &Lies) -> String {
    let mut parts = Vec::new();
    for (s, by) in &lies.tell {
        parts.push(format!("tells {s} his counts +{by}"));
    }
    if !lies.again.is_empty() {
        let who: Vec<&str> = lies.again.iter().map(String::as_str).collect();
        parts.push(format!("second pre-prepares to {}", who.join(", ")));
    }
    if !lies.retouch.is_empty() {
        let who: Vec<&str> = lies.retouch.iter().map(String::as_str).collect();
        parts.push(format!("changes his first commit to {}", who.join(", ")));
    }
    parts.push(format!(
        "of each message: {}% kept back, {}% another count, {}% changed \
         after tagging, {}% a second pre-prepare",
        lies.silent_pct, lies.fiddle_pct, lies.retouch_pct, lies.again_pct
    ));
    parts.join("; ")
}

/// The customers' counts: (time, shop, item, count), from the seed.
pub fn counts_for(seed: &str) -> Vec<(Millis, String, String, i64)> {
    let mut rng = Stream::new(seed, "hunt/counts");
    (0..COUNTS)
        .map(|_| {
            let at = rng.between(100, END - 2_000);
            let shop = SHOPS[rng.below(4) as usize].to_string();
            let item = ITEMS[rng.below(3) as usize].to_string();
            (at, shop, item, rng.between(0, 99) as i64)
        })
        .collect()
}

/// The hunt's shop: a correct shop or Gary's, and the planted bug if any.
pub struct Hunted {
    pub shop: Shop,
    plant: Option<Plant>,
    keys: Keys,
}

impl Hunted {
    /// quorum-2f: while a slot has 2f matching prepares or commits but not
    /// 2f + 1, make one more up in the name of a shop that sent none.
    fn planted(&mut self, now: Millis, out: &mut Vec<Effect<Msg>>) {
        for _ in 0..8 {
            let Some((from, body)) = self.short_by_one() else {
                return;
            };
            let me = self.shop.pbft().me().to_string();
            out.push(Effect::Note(format!(
                "(planted bug) {me} counts 2f matching votes as a quorum: \
                 it adds {from}'s {body}"
            )));
            let tag = self.keys.tag(&from, &body.text()).unwrap_or([0; 32]);
            let input = Input::Message {
                from,
                msg: Msg::Net { body, tag },
            };
            out.extend(self.shop.handle(now, input));
        }
    }

    fn short_by_one(&self) -> Option<(String, Body)> {
        let p = self.shop.pbft();
        let f = (p.quorum() - 1) / 2;
        let view = p.view();
        let primary = p.primary(view).to_string();
        let me = p.me();
        for (&seq, slot) in p.slots() {
            if p.ledger().contains_key(&seq) {
                continue;
            }
            if let Some((d, _)) = &slot.pre
                && !slot.prepared
            {
                let have = slot.prepares.values().filter(|x| *x == d).count();
                let gap = SHOPS.iter().find(|s| {
                    **s != primary
                        && **s != me
                        && !slot.prepares.contains_key(**s)
                });
                if have == 2 * f - 1
                    && let Some(g) = gap
                {
                    let body = Body::Prepare {
                        view,
                        seq,
                        digest: *d,
                    };
                    return Some((g.to_string(), body));
                }
            }
            let mut tally: BTreeMap<_, (usize, &Req)> = BTreeMap::new();
            for (d, r) in slot.commits.values() {
                tally.entry(*d).or_insert((0, r)).0 += 1;
            }
            let top = tally.iter().max_by_key(|(_, (c, _))| *c);
            let gap = SHOPS
                .iter()
                .find(|s| **s != me && !slot.commits.contains_key(**s));
            if let (Some((d, (c, r))), Some(g)) = (top, gap)
                && *c == 2 * f
            {
                let body = Body::Commit {
                    view,
                    seq,
                    digest: *d,
                    req: (*r).clone(),
                };
                return Some((g.to_string(), body));
            }
        }
        None
    }
}

impl Node for Hunted {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let mut out = self.shop.handle(now, input);
        if self.plant.is_some() {
            self.planted(now, &mut out);
        }
        out
    }

    fn status(&self) -> String {
        self.shop.status()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    Agreement,
    Liveness,
}

impl Rule {
    pub const ALL: [Rule; 2] = [Rule::Agreement, Rule::Liveness];

    pub fn name(self) -> &'static str {
        match self {
            Rule::Agreement => "agreement",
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
    pub primary: String,
    /// messages Gary changed, sent twice or kept back
    pub lies: u64,
    /// messages the correct shops refused, by check
    pub refused: BTreeMap<&'static str, u64>,
}

fn build(seed: &str, faults: &[Fault], setup: &Setup) -> Sim<Hunted> {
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
    sim.hide_messages(Msg::is_ask);
    let (view, lies) = lies_for(seed);
    for s in SHOPS {
        let keys = Keys::new(seed, s, &shops());
        let Ok(node) = Pbft::new(s, &shops(), 1, keys.clone(), view) else {
            continue;
        };
        let shop = if s == "gary" {
            let rng = Stream::new(seed, "lies/gary");
            Shop::Liar(Liar::new(node, keys.clone(), lies.clone(), rng))
        } else {
            Shop::Correct(node)
        };
        let plant = setup.plant;
        sim.add(s, Hunted { shop, plant, keys });
    }
    for f in faults {
        match f {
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
    for (at, shop, item, count) in counts_for(seed) {
        sim.customer(at, &shop, Msg::Customer { item, count });
    }
    sim
}

/// Agreement, then liveness, on the correct shops as they are at the end.
fn check(sim: &Sim<Hunted>) -> Option<Broken> {
    let correct = sim
        .nodes()
        .filter(|(_, h)| !h.shop.is_liar())
        .map(|(n, h)| (n.as_str(), h.shop.pbft().ledger()));
    if let Some((line, a, b, ra, rb)) = disagreements(correct).first() {
        return Some(Broken {
            rule: Rule::Agreement,
            what: format!(
                "line {line}: {a} wrote {} = {} ({}), {b} wrote {} = {} ({})",
                ra.item, ra.count, ra.by, rb.item, rb.count, rb.by
            ),
        });
    }
    // the counts a correct shop took after the faults, by (shop, number)
    let mut took: BTreeMap<&str, u64> = BTreeMap::new();
    let mut after: BTreeSet<(String, u64, Millis)> = BTreeSet::new();
    for s in &sim.counter {
        if !s.asked {
            continue;
        }
        let n = took.entry(s.node.as_str()).or_default();
        *n += 1;
        if s.at >= FAULTS_END && s.node != "gary" {
            after.insert((s.node.clone(), *n, s.at));
        }
    }
    for (shop, n, at) in after {
        for (name, h) in sim.nodes() {
            if h.shop.is_liar() {
                continue;
            }
            let on = h
                .shop
                .pbft()
                .ledger()
                .values()
                .any(|r| r.by == shop && r.n == n);
            if !on {
                return Some(Broken {
                    rule: Rule::Liveness,
                    what: format!(
                        "{shop}'s count {n}, taken at t={}, is not on \
                         {name}'s ledger by t={}",
                        secs(at),
                        secs(END)
                    ),
                });
            }
        }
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
    while sim.next(END) {
        events += 1;
    }
    let broken = check(&sim);
    let mut refused = BTreeMap::new();
    let mut lies = 0;
    let mut primary = String::new();
    for (_, h) in sim.nodes() {
        let p = h.shop.pbft();
        primary = p.primary(p.view()).to_string();
        match &h.shop {
            Shop::Liar(l) => lies += l.told,
            Shop::Correct(p) => {
                for (why, n) in &p.refused {
                    *refused.entry(*why).or_default() += n;
                }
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
        primary,
        lies,
        refused,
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
        "4 shops ({}), PBFT, f = 1: gary lies until t={}; {COUNTS} \
         customer counts; network faults until t={}, then calm until t={}",
        SHOPS.join(" "),
        secs(FAULTS_END),
        secs(FAULTS_END),
        secs(END)
    );
    if setup.plant.is_some() {
        s += "; planted bug: a quorum of 2f, not 2f + 1";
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
    let (mut events, mut lies, mut gary_led) = (0u64, 0u64, 0u64);
    let mut broke_led = 0u64;
    let mut refused: BTreeMap<&str, u64> = BTreeMap::new();
    for n in from..=to {
        let seed = n.to_string();
        let out = run(&seed, &network(&seed), setup);
        events += out.events;
        lies += out.lies;
        gary_led += u64::from(out.primary == "gary");
        for (why, k) in out.refused {
            *refused.entry(why).or_default() += k;
        }
        if let Some(b) = out.broken {
            println!("seed {seed}: {b}");
            by_rule.entry(b.rule).or_default().push(n);
            broke_led += u64::from(out.primary == "gary");
        }
    }
    let total = to - from + 1;
    let failed: usize = by_rule.values().map(Vec::len).sum();
    println!(
        "{total} seeds, {events} events: {} passed, {failed} broke a rule",
        total as usize - failed
    );
    println!(
        "gary was the primary in {gary_led} seeds and lied in {lies} \
         messages; {broke_led} of the seeds that broke a rule had him as \
         the primary"
    );
    let parts: Vec<String> =
        refused.iter().map(|(w, n)| format!("{w} {n}")).collect();
    println!("the correct shops refused: {}", parts.join(", "));
    for rule in Rule::ALL {
        let seeds = by_rule.get(&rule).map_or(&[][..], Vec::as_slice);
        let first = match seeds.first() {
            Some(s) => format!(" (first: seed {s})"),
            None => String::new(),
        };
        println!("  {:<10} {}{first}", rule.name(), seeds.len());
    }
}

fn one(seed: &str, args: &Args) {
    let all = network(seed);
    let (view, lies) = lies_for(seed);
    println!("seed {seed}: {}", setup_line(&args.setup));
    println!(
        "view {view}, the primary is {}; gary {}",
        SHOPS[view as usize % 4],
        describe(&lies)
    );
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
        None => println!("the seed's network faults, {}:", all.len()),
        Some(_) => println!(
            "network faults kept: {} of the seed's {}:",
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
    println!("{} events; gary lied in {} messages", out.events, out.lies);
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
        "shrunk in {runs} runs: {} of {} network fault(s) still break {}{}",
        numbers.len(),
        faults.len(),
        b.rule.name(),
        if numbers.is_empty() { "" } else { ":" }
    );
    for (n, f) in keep.iter().map(|&k| &faults[k - 1]) {
        println!("  {n:>2}  {f}");
    }
    let list: Vec<String> = numbers.iter().map(|n| n.to_string()).collect();
    let plant = match args.setup.plant {
        Some(p) => format!(" --plant {}", p.name()),
        None => String::new(),
    };
    println!(
        "replay: cargo run -q --release -- hunt --protocol pbft --seed {seed} --keep {}{plant}",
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
        let a = run("17", &network("17"), &s);
        let b = run("17", &network("17"), &s);
        assert_eq!(a.events, b.events);
        assert_eq!(a.lies, b.lies);
    }

    #[test]
    fn the_rules_hold_with_a_liar_and_no_network_faults() {
        for n in 1..=8 {
            let out = run(&n.to_string(), &[], &Setup::default());
            assert!(out.broken.is_none(), "{:?}", out.broken.map(|b| b.what));
        }
    }

    #[test]
    fn quorum_2f_is_caught() {
        let s = Setup {
            plant: Some(Plant::Quorum2f),
            trace: None,
        };
        let caught = (1..=40).any(|n| {
            run(&n.to_string(), &[], &s)
                .broken
                .is_some_and(|b| b.rule == Rule::Agreement)
        });
        assert!(caught);
    }
}
