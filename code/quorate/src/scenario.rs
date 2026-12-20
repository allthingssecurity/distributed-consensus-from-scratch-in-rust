//! `quorate sim`: the simulator's named runs, one row each in SCENARIOS.
//!
//!   QUORATE_SEED=swaledale quorate sim [--scenario NAME]
//!       [--lose PERCENT] [--duplicate PERCENT] [--delay MIN..MAX]
//!       [--clock till|lamport|vector|hlc]
//!   quorate sim --list
//!
//! The seed comes from QUORATE_SEED. If it is not set, the run makes a
//! fresh seed from the computer's clock and prints it on standard error,
//! so that the run can still be replayed.

use crate::clock::{HOUR, TillClock, clock_time};
use crate::node::{Millis, Node};
use crate::sim::{Cut, Faults, Sim};
use crate::stamp::{Show, Stamped, Tagged};
use crate::till::{Msg, Till, Unsure};
use crate::wan::Wan;

/// How long a customer at Tom's or Alan's till waits for the book.
pub(crate) const PATIENCE: Millis = 300;
/// No run goes past this pretend time (10 simulated seconds).
pub(crate) const UNTIL: Millis = 10_000;

/// Fault rates given on the command line: each one given replaces the
/// scenario's own; the others stay as the scenario sets them.
#[derive(Clone, Debug, Default)]
pub struct Rates {
    pub lose: Option<u64>,
    pub duplicate: Option<u64>,
    pub delay: Option<(Millis, Millis)>,
    /// which clock a chapter 2 scenario prints (`--clock`)
    pub clock: Option<Show>,
    /// chapter 4: the election timeout's range (`--timeout`)
    pub timeout: Option<(Millis, Millis)>,
    /// chapter 4: delays between places (`--wan FILE --place ...`)
    pub wan: Option<Wan>,
}

impl Rates {
    pub(crate) fn over(&self, mut f: Faults) -> Faults {
        f.lose = self.lose.unwrap_or(f.lose);
        f.duplicate = self.duplicate.unwrap_or(f.duplicate);
        f.delay = self.delay.unwrap_or(f.delay);
        f
    }
}

/// A scenario: the seed and the command line's rates in, lines out.
type Scenario = fn(&str, &Rates) -> Vec<String>;

/// (name, what it shows, the function). The first is the default.
pub const SCENARIOS: &[(&str, &str, Scenario)] = &[
    (
        "saturday",
        "three shops, two sacks, faults from the seed",
        saturday,
    ),
    ("last-sack", "two tills sell one sack; no faults", last_sack),
    ("cut-off", "tom and alan cut off from ruth's book", cut_off),
    (
        "cannot-tell",
        "a lost message, a slow one, a crash",
        cannot_tell,
    ),
    (
        "receipts",
        "the last sack again; the tills' clocks drift",
        receipts,
    ),
    (
        "set-back",
        "receipts, with ruth's till set right at t=0.100",
        set_back,
    ),
    ("drift", "three till clocks over a week", drift),
    (
        "gossip",
        "slips spread by gossip; tom cut off",
        crate::copies::gossip,
    ),
    (
        "counter",
        "a grow-only counter; alan cut off",
        crate::copies::counter,
    ),
    (
        "returned-sack",
        "an add of -1 to the counter",
        crate::copies::returned_sack,
    ),
    (
        "quorum",
        "a sale and a count, R and W",
        crate::copies::quorum,
    ),
    (
        "sunday",
        "two sales at once; last-writer-wins",
        crate::copies::sunday,
    ),
    (
        "naive-store",
        "the naive store, whole and cut",
        crate::copies::naive_store,
    ),
    (
        "election",
        "three shops elect a book-keeper; no faults",
        crate::raft::scenarios::election,
    ),
    (
        "split-vote",
        "timeouts 10 ms apart, then 150 ms apart",
        crate::raft::scenarios::split_vote,
    ),
    (
        "rejoin",
        "tom cut off for 3 s, then back; plain and PreVote",
        crate::raft::scenarios::rejoin,
    ),
    (
        "partial",
        "the leader and one shop cannot reach each other",
        crate::raft::scenarios::partial,
    ),
    (
        "isolated",
        "the leader cut off from both others",
        crate::raft::scenarios::isolated,
    ),
    (
        "one-way",
        "a leader whose answers are lost one way",
        crate::raft::scenarios::one_way,
    ),
    (
        "far",
        "london, us-east and mumbai; two timeout ranges",
        crate::raft::scenarios::far,
    ),
    (
        "append",
        "customers at the leader and at both followers",
        crate::raft::ledger::append,
    ),
    (
        "repair",
        "a follower's ledger disagrees with the new leader's",
        crate::raft::ledger::repair,
    ),
    (
        "figure-8",
        "the Raft paper's Figure 8 on three shops, twice",
        crate::raft::ledger::figure_8,
    ),
    (
        "far-writes",
        "london, us-east and mumbai; writes at each; london cut off",
        crate::raft::ledger::far_writes,
    ),
    (
        "forgot-vote",
        "alan votes, crashes and restarts: no disk, then his disk",
        crate::raft::crash::forgot_vote,
    ),
    (
        "flood",
        "alan's process stops mid-writes and starts again from disk",
        crate::raft::crash::flood,
    ),
    (
        "stock-take",
        "snapshots every 10 lines; alan back after 3 s gets one",
        crate::raft::crash::stock_take,
    ),
    (
        "jess-joins",
        "jess joins as a learner, catches up and becomes a voter",
        crate::raft::crash::jess_joins,
    ),
    (
        "two-changes",
        "four shops, two changes: the 2014 rules, then the 2015 rule",
        crate::raft::crash::two_changes,
    ),
    (
        "stale-read",
        "the leader cut off; reads there alone, by ReadIndex, by lease",
        crate::raft::reads::stale_read,
    ),
    (
        "lease-drift",
        "the lease run, the old leader's till running slow",
        crate::raft::reads::lease_drift,
    ),
    (
        "read-cost",
        "london, us-east and mumbai: ledger, ReadIndex and lease reads",
        crate::raft::reads::read_cost,
    ),
    (
        "market",
        "five shops, EPaxos*: a lone write, then two to one key",
        crate::leaderless::scenarios::market,
    ),
    (
        "market-accord",
        "the market's writes, Accord-style; then with a reorder buffer",
        crate::leaderless::scenarios::market_accord,
    ),
    (
        "market-crash",
        "tom crashes after his PreAccepts; the others recover his write",
        crate::leaderless::scenarios::market_crash,
    ),
    (
        "market-recover",
        "alan recovers tom's write: with validation, then without",
        crate::leaderless::scenarios::market_recover,
    ),
    (
        "market-far",
        "five places: Raft, EPaxos* and Accord-style, waits at each shop",
        crate::leaderless::scenarios::market_far,
    ),
    (
        "ledger",
        "PBFT's normal case: pre-prepare, prepare, commit on four shops",
        crate::bft::scenarios::ledger,
    ),
    (
        "gary-lies",
        "PBFT with Gary the primary, telling shops different counts",
        crate::bft::scenarios::gary_lies,
    ),
    (
        "chain",
        "chained HotStuff: a block a view, Gary silent in view 4",
        crate::bft::scenarios::chain,
    ),
    (
        "dag",
        "a DAG of blocks, Bullshark's commit rule, Gary two-faced in round 1",
        crate::bft::scenarios::dag,
    ),
];

/// The three shops: ruth keeps the book, which starts at `sacks`.
fn shops(seed: &str, faults: Faults, sacks: i64, tom: Unsure) -> Sim<Till> {
    let mut sim = Sim::new(seed, faults);
    sim.add("ruth", Till::book(sacks));
    sim.add("tom", Till::new("ruth", sacks, PATIENCE, tom));
    let alan = Till::new("ruth", sacks, PATIENCE, Unsure::TurnAway);
    sim.add("alan", alan);
    sim
}

/// A node that sells sacks: a till, or a till with clocks around it.
trait Sells {
    fn sold(&self) -> u32;
}

impl Sells for Till {
    fn sold(&self) -> u32 {
        self.sacks_sold()
    }
}

impl Sells for Stamped<Till> {
    fn sold(&self) -> u32 {
        self.inner().sacks_sold()
    }
}

/// Run to the end and print: the setting, the trace, each shop's state,
/// and the sacks sold against the sacks there were.
fn report<N: Node + Sells>(
    name: &str,
    sim: &mut Sim<N>,
    sacks: i64,
) -> Vec<String> {
    let head = format!("scenario {name}: {}", sim.describe());
    report_after(vec![head], sim, sacks)
}

/// `report`, with the run's opening lines given.
fn report_after<N: Node + Sells>(
    mut out: Vec<String>,
    sim: &mut Sim<N>,
    sacks: i64,
) -> Vec<String> {
    sim.run(UNTIL);
    out.append(&mut sim.trace.clone());
    out.append(&mut sim.finish());
    let bought: u32 = sim.nodes().map(|(_, t)| t.sold()).sum();
    let took = if bought == 1 { "sack" } else { "sacks" };
    let was = if sacks == 1 { "was" } else { "were" };
    out.push(format!(
        "customers bought {bought} {took}; there {was} {sacks}"
    ));
    out
}

fn saturday(seed: &str, rates: &Rates) -> Vec<String> {
    let faults = rates.over(Faults {
        lose: 20,
        duplicate: 10,
        delay: (20, 300),
        crash: 0,
        crash_within: 0,
    });
    let mut sim = shops(seed, faults, 2, Unsure::TurnAway);
    for (at, till) in [
        (0, "tom"),
        (100, "alan"),
        (500, "tom"),
        (700, "alan"),
        (900, "tom"),
    ] {
        sim.customer(at, till, Msg::Buy);
    }
    report("saturday", &mut sim, 2)
}

fn last_sack(seed: &str, rates: &Rates) -> Vec<String> {
    let faults = rates.over(Faults::none(60));
    let mut sim = shops(seed, faults, 1, Unsure::TurnAway);
    sim.customer(0, "tom", Msg::Buy);
    sim.customer(90, "ruth", Msg::Buy);
    report("last-sack", &mut sim, 1)
}

fn cut_off(seed: &str, rates: &Rates) -> Vec<String> {
    let faults = rates.over(Faults::none(60));
    // tom sells from the count he last heard when unsure; alan turns
    // customers away
    let mut sim = shops(seed, faults, 1, Unsure::SellAnyway);
    let side = vec!["ruth".to_string()];
    sim.cut(Cut {
        side,
        from: 0,
        until: 2_000,
    });
    sim.customer(0, "tom", Msg::Buy);
    sim.customer(20, "alan", Msg::Buy);
    sim.customer(100, "ruth", Msg::Buy);
    report("cut-off", &mut sim, 1)
}

fn cannot_tell(seed: &str, rates: &Rates) -> Vec<String> {
    let mut out = Vec::new();
    for (name, case) in [("lost", 0), ("slow", 1), ("crashed", 2)] {
        // the slow run's messages take 400 ms, longer than tom waits
        let delay = if case == 1 { 400 } else { 60 };
        let faults = rates.over(Faults::none(delay));
        let mut sim = shops(seed, faults, 1, Unsure::TurnAway);
        match case {
            0 => {
                let side = vec!["ruth".to_string()];
                sim.cut(Cut {
                    side,
                    from: 0,
                    until: 2_000,
                });
            }
            2 => sim.crash_at(0, "ruth"),
            _ => {}
        }
        sim.customer(0, "tom", Msg::Buy);
        out.append(&mut report(&format!("cannot-tell, {name}"), &mut sim, 1));
        out.push(String::new());
    }
    out.pop();
    out
}

// ---- chapter 2: the tills' own clocks ----

/// Chapter 2's Saturday: the true time at t=0 is 10:41:00.000.
pub(crate) const TEN_41: Millis = (10 * 3600 + 41 * 60) * 1000;
/// The tills were last set right a week before: 168 hours.
pub(crate) const WEEK: i64 = 7 * 24 * HOUR;

/// Each shop's till: ruth's gains 50 ms an hour, tom's loses 25 ms an
/// hour, alan's keeps time (he sets it by the radio each morning).
pub(crate) const TILLS: [(&str, i64); 3] =
    [("ruth", 50), ("tom", -25), ("alan", 0)];

pub(crate) fn till_clock(gain_per_hour: i64, set_at: i64) -> TillClock {
    TillClock {
        start: TEN_41,
        gain_per_hour,
        set_at,
    }
}

/// How a till keeps time, in words.
pub(crate) fn rate(gain: i64) -> String {
    match gain {
        0 => "keeps time:".to_string(),
        g if g > 0 => format!("gains {g} ms an hour:"),
        g => format!("loses {} ms an hour:", -g),
    }
}

/// The three shops with clocks around their tills; every till texts the
/// other two after a sale. Ruth's book starts at 1 sack; a customer comes
/// to tom's till at 0 ms and one to ruth's at 90 ms.
fn clocked(seed: &str, rates: &Rates) -> Sim<Stamped<Till>> {
    let show = rates.clock.unwrap_or(Show::Till);
    let mut sim = Sim::new(seed, rates.over(Faults::none(60)));
    let shops = ["ruth", "tom", "alan"];
    let book = Till::book(1).telling(&["tom", "alan"]);
    let away = Unsure::TurnAway;
    let tom = Till::new("ruth", 1, PATIENCE, away).telling(&["alan"]);
    let alan = Till::new("ruth", 1, PATIENCE, away);
    sim.add("ruth", Stamped::new("ruth", &shops, show, book));
    sim.add("tom", Stamped::new("tom", &shops, show, tom));
    sim.add("alan", Stamped::new("alan", &shops, show, alan));
    for (shop, gain) in TILLS {
        sim.set_clock(shop, till_clock(gain, -WEEK));
    }
    for (at, till) in [(0, "tom"), (90, "ruth")] {
        sim.customer(at, till, Tagged::plain(Msg::Buy));
    }
    sim
}

/// A clocked run's first lines: the setting, then each till's clock.
fn clock_head(name: &str, sim: &Sim<Stamped<Till>>) -> Vec<String> {
    let mut head = vec![
        format!("scenario {name}: {}", sim.describe()),
        format!(
            "till clocks at t=0 (true time {}), last set right 168 hours \
             before:",
            clock_time(TEN_41)
        ),
    ];
    for (shop, gain) in TILLS {
        let reads = clock_time(sim.reading(shop));
        head.push(format!("  {shop:<8} {:<22} reads {reads}", rate(gain)));
    }
    head
}

fn receipts(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = clocked(seed, rates);
    let head = clock_head("receipts", &sim);
    report_after(head, &mut sim, 1)
}

fn set_back(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = clocked(seed, rates);
    // a time server sets ruth's till right between her sale and tom's news
    sim.set_right_at(100, "ruth");
    let head = clock_head("set-back", &sim);
    report_after(head, &mut sim, 1)
}

/// Three tills set right at the same moment, read an hour, a day and a
/// week later.
fn drift(_seed: &str, _rates: &Rates) -> Vec<String> {
    let mut out = vec![
        format!(
            "scenario drift: till clocks set right at t=0 (true time {})",
            clock_time(TEN_41)
        ),
        "rates: ruth gains 50 ms an hour, tom loses 25, alan keeps time"
            .to_string(),
    ];
    let mut row = format!("{:<13}", "");
    for (shop, _) in TILLS {
        row += &format!("  {shop:<12}");
    }
    out.push(row.trim_end().to_string());
    let hour = HOUR as Millis;
    let times = [
        ("t=0", 0),
        ("1 hour later", hour),
        ("1 day later", 24 * hour),
        ("1 week later", 7 * 24 * hour),
    ];
    for (when, t) in times {
        let mut row = format!("{when:<13}");
        for (_, gain) in TILLS {
            let reads = clock_time(till_clock(gain, 0).reading(t));
            row += &format!("  {reads}");
        }
        out.push(row);
    }
    out
}

/// The seed: QUORATE_SEED, or a fresh one printed on standard error.
pub fn seed_from_env() -> String {
    match std::env::var("QUORATE_SEED") {
        Ok(s) if !s.is_empty() => s,
        _ => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() ^ d.as_secs() as u32)
                .unwrap_or(0);
            let s = format!("{nanos:08x}");
            eprintln!(
                "{}: QUORATE_SEED is not set; this run's seed is {s} \
                 (QUORATE_SEED={s} replays it)",
                running()
            );
            s
        }
    }
}

/// The running command, for messages: "quorate sim", "quorate raft" or a
/// program's own name ("quorate-kv").
fn running() -> String {
    let mut args = std::env::args();
    let prog = args
        .next()
        .and_then(|p| {
            let name = std::path::Path::new(&p).file_name()?.to_str()?;
            Some(name.to_string())
        })
        .unwrap_or_else(|| "quorate".into());
    match args.next() {
        Some(cmd) if prog == "quorate" && !cmd.starts_with('-') => {
            format!("{prog} {cmd}")
        }
        _ => prog,
    }
}

fn percent(v: &str) -> Result<u64, String> {
    match v.parse::<u64>() {
        Ok(p) if p <= 100 => Ok(p),
        _ => Err(format!("{v:?} is not a percentage from 0 to 100")),
    }
}

pub(crate) fn range(v: &str) -> Result<(Millis, Millis), String> {
    let bad = || format!("{v:?} is not MIN..MAX in milliseconds (20..300)");
    let (lo, hi) = v.split_once("..").ok_or_else(bad)?;
    let lo = lo.parse::<Millis>().map_err(|_| bad())?;
    let hi = hi.parse::<Millis>().map_err(|_| bad())?;
    if lo > hi || hi > 60_000 {
        return Err(bad());
    }
    Ok((lo, hi))
}

/// `quorate sim ...`
pub fn main(args: &[String]) -> Result<(), String> {
    let mut name = SCENARIOS[0].0;
    let mut rates = Rates::default();
    let mut wan_file = None;
    let mut place = None;
    let mut words = args.iter();
    while let Some(w) = words.next() {
        let mut value =
            || words.next().ok_or_else(|| format!("{w} needs a value"));
        match w.as_str() {
            "--list" => {
                for (n, help, _) in SCENARIOS {
                    println!("{n:<12} {help}");
                }
                return Ok(());
            }
            "--scenario" => name = value()?,
            "--lose" => rates.lose = Some(percent(value()?)?),
            "--duplicate" => rates.duplicate = Some(percent(value()?)?),
            "--delay" => rates.delay = Some(range(value()?)?),
            "--timeout" => {
                let t = range(value()?)?;
                if t.0 == 0 {
                    return Err(
                        "--timeout: the shortest must be above 0".into()
                    );
                }
                rates.timeout = Some(t);
            }
            "--wan" => wan_file = Some(value()?.clone()),
            "--place" => place = Some(Wan::places(value()?)?),
            "--clock" => {
                let v = value()?;
                let bad = || {
                    format!("{v:?} is not a clock: till, lamport, vector, hlc")
                };
                rates.clock = Some(Show::from_name(v).ok_or_else(bad)?);
            }
            _ => return Err(format!("unknown argument {w:?} (try --list)")),
        }
    }
    match (wan_file, place) {
        (Some(file), Some(place)) => {
            let tsv = std::fs::read_to_string(&file)
                .map_err(|e| format!("--wan {file}: {e}"))?;
            let at: Vec<(&str, &str)> = place
                .iter()
                .map(|(n, p)| (n.as_str(), p.as_str()))
                .collect();
            rates.wan =
                Some(Wan::parse(&tsv, &at, crate::raft::scenarios::JITTER)?);
        }
        (None, None) => {}
        _ => {
            return Err(
                "--wan FILE and --place SHOP=PLACE,... go together".into()
            );
        }
    }
    let Some((_, _, run)) = SCENARIOS.iter().find(|s| s.0 == name) else {
        return Err(format!("no scenario {name:?} (try --list)"));
    };
    for line in run(&seed_from_env(), &rates) {
        println!("{line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(lines: &[String], want: &str) -> bool {
        lines.iter().any(|l| l == want)
    }

    #[test]
    fn last_sack_is_the_by_hand_trace() {
        let out = last_sack("swaledale", &Rates::default());
        for want in [
            "t=0.000 tom      message 1 to ruth: any flour left?",
            "t=0.060 ruth     message 2 to tom: 1 left",
            "t=0.090 ruth     book: 0 left",
            "t=0.120 tom      message 3 to ruth: sold 1",
            "t=0.180 ruth     book: -1 left",
            "customers bought 2 sacks; there was 1",
        ] {
            assert!(has(&out, want), "missing {want:?} in {out:#?}");
        }
    }

    #[test]
    fn last_sack_does_not_use_the_seed() {
        assert_eq!(last_sack("swaledale", &Rates::default()), {
            let mut o = last_sack("heather", &Rates::default());
            o[0] = o[0].replace("seed heather", "seed swaledale");
            o
        });
    }

    #[test]
    fn saturday_with_swaledale() {
        let out = saturday("swaledale", &Rates::default());
        for want in [
            "t=0.336 sim      message 5 lost",
            "t=0.922 sim      message 10 duplicated",
            "t=1.157 ruth     book: -1 left",
            "customers bought 2 sacks; there were 2",
        ] {
            assert!(has(&out, want), "missing {want:?} in {out:#?}");
        }
    }

    #[test]
    fn duplicates_off_changes_only_the_copy() {
        let rates = Rates {
            duplicate: Some(0),
            ..Rates::default()
        };
        let out = saturday("swaledale", &rates);
        let with = saturday("swaledale", &Rates::default());
        assert!(!out.iter().any(|l| l.contains("duplicated")));
        assert!(has(&out, "t=1.008 ruth     book: 0 left"));
        // every trace line of the run with copies, but the copy's, is
        // here: turning one fault off moves no other fault
        let copy =
            |l: &String| l.contains("duplicated") || l.starts_with("t=1.157");
        let kept = with.iter().filter(|l| l.starts_with("t=") && !copy(l));
        assert!(kept.clone().count() > 40);
        assert!(kept.into_iter().all(|l| out.contains(l)));
    }

    #[test]
    fn a_seed_replays_exactly() {
        assert_eq!(
            saturday("swaledale", &Rates::default()),
            saturday("swaledale", &Rates::default())
        );
        assert_ne!(
            saturday("swaledale", &Rates::default()),
            saturday("heather", &Rates::default())
        );
    }

    #[test]
    fn cut_off_tom_sells_alan_turns_away() {
        let out = cut_off("swaledale", &Rates::default());
        assert!(has(&out, "t=0.300 tom      to customer: one sack is yours"));
        assert!(has(
            &out,
            "t=0.320 alan     to customer: sorry, no answer from the book"
        ));
        assert!(has(&out, "customers bought 2 sacks; there was 1"));
    }

    #[test]
    fn cannot_tell_tom_sees_the_same_three_times() {
        let out = cannot_tell("swaledale", &Rates::default());
        let runs: Vec<Vec<&String>> = out
            .split(|l| l.is_empty())
            .map(|run| {
                run.iter()
                    .filter(|l| l.get(8..17) == Some("tom      "))
                    .filter(|l| l.as_str() < "t=0.301")
                    .collect()
            })
            .collect();
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0], runs[1]);
        assert_eq!(runs[1], runs[2]);
        assert_eq!(runs[0].len(), 5);
    }

    #[test]
    fn bad_arguments_are_refused_not_panics() {
        let s =
            |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(main(&s(&["--lose", "120"])).is_err());
        assert!(main(&s(&["--delay", "300..20"])).is_err());
        assert!(main(&s(&["--delay"])).is_err());
        assert!(main(&s(&["--scenario", "nowhere"])).is_err());
        assert!(main(&s(&["--frobnicate"])).is_err());
    }
    fn with_clock(show: Show) -> Rates {
        Rates {
            clock: Some(show),
            ..Rates::default()
        }
    }

    #[test]
    fn receipts_put_tom_first_by_the_tills() {
        let out = receipts("swaledale", &Rates::default());
        for want in [
            "  ruth     gains 50 ms an hour:   reads 10:41:08.400",
            "  tom      loses 25 ms an hour:   reads 10:40:55.800",
            "t=0.090 ruth     to customer: one sack is yours \
             [till 10:41:08.490]",
            "t=0.120 tom      to customer: one sack is yours \
             [till 10:40:55.920]",
            "customers bought 2 sacks; there was 1",
        ] {
            assert!(has(&out, want), "missing {want:?} in {out:#?}");
        }
    }

    #[test]
    fn receipts_by_lamport_are_the_by_hand_stamps() {
        let out = receipts("swaledale", &with_clock(Show::Lamport));
        for want in [
            "t=0.060 ruth     clock: max(0, 1) + 1 = 2",
            "t=0.090 ruth     to customer: one sack is yours [lamport 4]",
            "t=0.120 tom      clock: max(1, 3) + 1 = 4",
            "t=0.120 tom      to customer: one sack is yours [lamport 5]",
            "t=0.090 ruth     message 4 to alan: sold 1 [lamport 6]",
            "t=0.180 alan     clock: max(7, 7) + 1 = 8",
        ] {
            assert!(has(&out, want), "missing {want:?} in {out:#?}");
        }
    }

    #[test]
    fn receipts_by_vector_neither_sale_came_first() {
        let out = receipts("swaledale", &with_clock(Show::Vector));
        for want in [
            "t=0.090 ruth     to customer: one sack is yours \
             [ruth 3, tom 1, alan 0]",
            "t=0.120 tom      to customer: one sack is yours \
             [ruth 2, tom 3, alan 0]",
            "t=0.180 alan     clock: [ruth 5, tom 5, alan 2]",
        ] {
            assert!(has(&out, want), "missing {want:?} in {out:#?}");
        }
    }

    #[test]
    fn set_back_the_till_goes_back_and_the_hlc_does_not() {
        let out = set_back("swaledale", &with_clock(Show::Hlc));
        for want in [
            "t=0.090 ruth     to customer: one sack is yours \
             [hlc (10:41:08.490, 0)]",
            "t=0.100 sim      ruth's till set right: \
             10:41:08.500 to 10:41:00.100",
            "t=0.120 tom      clock: till 10:40:55.920; \
             hlc (10:41:08.460, 2)",
            "t=0.180 ruth     clock: till 10:41:00.180; \
             hlc (10:41:08.490, 3)",
        ] {
            assert!(has(&out, want), "missing {want:?} in {out:#?}");
        }
    }

    #[test]
    fn the_clocks_change_no_sale() {
        // the same trace lines, but for the stamps, under every clock
        let strip = |l: &String| l.split(" [").next().unwrap_or("").to_string();
        let lines = |show| {
            receipts("swaledale", &with_clock(show))
                .iter()
                .filter(|l| l.starts_with("t=") && !l.contains("clock:"))
                .map(strip)
                .collect::<Vec<_>>()
        };
        let till = lines(Show::Till);
        assert_eq!(till.len(), 20);
        for show in [Show::Lamport, Show::Vector, Show::Hlc] {
            assert_eq!(lines(show), till);
        }
    }

    #[test]
    fn drift_after_an_hour_a_day_a_week() {
        let out = drift("swaledale", &Rates::default());
        assert!(has(
            &out,
            "1 hour later   11:41:00.050  11:40:59.975  11:41:00.000"
        ));
        assert!(has(
            &out,
            "1 week later   10:41:08.400  10:40:55.800  10:41:00.000"
        ));
    }

    #[test]
    fn a_wrong_clock_name_is_refused() {
        let s =
            |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(main(&s(&["--clock", "sundial"])).is_err());
        assert!(main(&s(&["--clock"])).is_err());
    }
}
