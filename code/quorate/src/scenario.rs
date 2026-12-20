//! `quorate sim`: the simulator's named runs, one row each in SCENARIOS.
//!
//!   QUORATE_SEED=swaledale quorate sim [--scenario NAME]
//!       [--lose PERCENT] [--duplicate PERCENT] [--delay MIN..MAX]
//!   quorate sim --list
//!
//! The seed comes from QUORATE_SEED. If it is not set, the run makes a
//! fresh seed from the computer's clock and prints it on standard error,
//! so that the run can still be replayed.

use crate::node::Millis;
use crate::sim::{Cut, Faults, Sim};
use crate::till::{Msg, Till, Unsure};

/// How long a customer at Tom's or Alan's till waits for the book.
const PATIENCE: Millis = 300;
/// No run goes past this pretend time (10 simulated seconds).
const UNTIL: Millis = 10_000;

/// Fault rates given on the command line: each one given replaces the
/// scenario's own; the others stay as the scenario sets them.
#[derive(Clone, Debug, Default)]
pub struct Rates {
    pub lose: Option<u64>,
    pub duplicate: Option<u64>,
    pub delay: Option<(Millis, Millis)>,
}

impl Rates {
    fn over(&self, mut f: Faults) -> Faults {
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

/// Run to the end and print: the setting, the trace, each shop's state,
/// and the sacks sold against the sacks there were.
fn report(name: &str, sim: &mut Sim<Till>, sacks: i64) -> Vec<String> {
    sim.run(UNTIL);
    let mut out = vec![format!("scenario {name}: {}", sim.describe())];
    out.append(&mut sim.trace.clone());
    out.append(&mut sim.finish());
    let bought: u32 = sim.nodes().map(|(_, t)| t.sacks_sold()).sum();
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
                "quorate sim: QUORATE_SEED is not set; this run's seed is \
                 {s} (QUORATE_SEED={s} replays it)"
            );
            s
        }
    }
}

fn percent(v: &str) -> Result<u64, String> {
    match v.parse::<u64>() {
        Ok(p) if p <= 100 => Ok(p),
        _ => Err(format!("{v:?} is not a percentage from 0 to 100")),
    }
}

fn range(v: &str) -> Result<(Millis, Millis), String> {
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
            _ => return Err(format!("unknown argument {w:?} (try --list)")),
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
}
