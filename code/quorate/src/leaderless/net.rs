//! `quorate epaxos` and `quorate accord`: market day on a real network,
//! over chapter 3's UDP driver. Each shop is one process; its name, its
//! address and the others' come from `QUORATE_LISTEN` and
//! `QUORATE_PEERS`, as for `quorate raft`.
//!
//!   quorate epaxos --start-at MS --until SECONDS [--writes MS]
//!       [--shared PERCENT] [--patience MS]
//!   quorate accord --start-at MS --until SECONDS [--writes MS]
//!       [--shared PERCENT] [--hold MS]
//!
//! `--writes MS` has a customer at each shop write every MS ms, from 2 s
//! after the start to 2 s before the end, to the shop's own key or,
//! `--shared` percent of the time (default 0), to key 0, which every shop
//! writes (leaderless::writes; which writes go to key 0 comes from
//! QUORATE_SEED). EPaxos*'s `--patience` (default 2000 ms) is how long a
//! command may wait before a shop recovers it; Accord-style's `--hold`
//! (default 0) is its reorder buffer. Only the shops' own notes and the
//! customers' requests and answers are printed, not the messages between
//! shops.

use super::accord::{self, Accord};
use super::epaxos::{self, EPaxos, Timing};
use super::writes;
use crate::rng::Stream;
use crate::scenario::seed_from_env;
use crate::udp::{Plan, run, wall};

struct Opts {
    start_at: u64,
    until: u64,
    every: Option<u64>,
    shared: u64,
    patience: u64,
    hold: u64,
}

fn parse(args: &[String], accord: bool) -> Result<Opts, String> {
    let mut o = Opts {
        start_at: wall() + 1000,
        until: 10_000,
        every: None,
        shared: 0,
        patience: Timing::WORLD.patience,
        hold: 0,
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it.next().ok_or(format!("{flag} needs a value"))?;
        let num = |s: &str| {
            s.parse::<u64>().map_err(|_| format!("{s:?}: not a number"))
        };
        match flag.as_str() {
            "--start-at" => {
                o.start_at = match value.strip_prefix("now+") {
                    Some(ms) => wall() + num(ms)?,
                    None => num(value)?,
                }
            }
            "--until" => o.until = num(value)? * 1000,
            "--writes" => o.every = Some(num(value)?.max(1)),
            "--shared" => {
                o.shared = num(value)?;
                if o.shared > 100 {
                    return Err("--shared: a percentage, 0 to 100".into());
                }
            }
            "--patience" if !accord => o.patience = num(value)?.max(1),
            "--hold" if accord => o.hold = num(value)?,
            _ => return Err(format!("no option {flag}")),
        }
    }
    Ok(o)
}

fn members() -> Result<Vec<String>, String> {
    let peers =
        crate::udp::peers(&std::env::var("QUORATE_PEERS").unwrap_or_default())?;
    Ok(peers.keys().cloned().collect())
}

/// `quorate epaxos ...`
pub fn epaxos_main(args: &[String]) -> Result<(), String> {
    let o = parse(args, false)?;
    let seed = seed_from_env();
    let all = members()?;
    let customers = match o.every {
        Some(ms) => writes(
            &all,
            ms,
            2_000,
            o.until.saturating_sub(2_000),
            o.shared,
            &seed,
        )
        .into_iter()
        .map(|(t, s, w)| (t, s, epaxos::Msg::Kv(w)))
        .collect(),
        None => Vec::new(),
    };
    let plan = Plan {
        start_at: o.start_at,
        until: o.until,
        customers,
        hide: |m| !matches!(m, epaxos::Msg::Kv(_)),
        changes: false,
        data: None,
    };
    eprintln!(
        "quorate epaxos: {} shops, patience {} ms, {}% of writes to key 0",
        all.len(),
        o.patience,
        o.shared
    );
    let timing = Timing {
        patience: o.patience,
        tick: Timing::WORLD.tick,
    };
    run(
        |me, all| {
            let rng = Stream::new(&seed, &format!("recover/{me}"));
            EPaxos::new(me, all, timing, rng)
        },
        plan,
    )
}

/// `quorate accord ...`
pub fn accord_main(args: &[String]) -> Result<(), String> {
    let o = parse(args, true)?;
    let seed = seed_from_env();
    let all = members()?;
    let customers = match o.every {
        Some(ms) => writes(
            &all,
            ms,
            2_000,
            o.until.saturating_sub(2_000),
            o.shared,
            &seed,
        )
        .into_iter()
        .map(|(t, s, w)| (t, s, accord::Msg::Kv(w)))
        .collect(),
        None => Vec::new(),
    };
    let plan = Plan {
        start_at: o.start_at,
        until: o.until,
        customers,
        hide: |m| !matches!(m, accord::Msg::Kv(_)),
        changes: false,
        data: None,
    };
    eprintln!(
        "quorate accord: {} shops, reorder buffer {} ms, {}% of writes to key 0",
        all.len(),
        o.hold,
        o.shared
    );
    let hold = o.hold;
    run(|me, all| Accord::new(me, all, hold), plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_options_are_refused() {
        let s =
            |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(epaxos_main(&s(&["--shared", "101"])).is_err());
        assert!(epaxos_main(&s(&["--hold", "5"])).is_err());
        assert!(accord_main(&s(&["--patience", "5"])).is_err());
        assert!(accord_main(&s(&["--writes"])).is_err());
    }
}
