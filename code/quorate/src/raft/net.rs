//! `quorate raft`: the election node on a real network, over chapter 3's
//! UDP driver. Each shop is one process; its name, its address and the
//! others' come from `QUORATE_LISTEN` and `QUORATE_PEERS`, as for
//! `quorate gossip`. On the Mac the three shops listen on 127.0.0.1, ports
//! 4721 to 4723; on the world lab, on each machine's own address.
//!
//!   quorate raft --start-at MS --until SECONDS [--timeout MIN..MAX]
//!       [--heartbeat MS] [--prevote on|off] [--check-quorum on|off]
//!       [--prefer SHOP] [--writes MS]
//!
//! The defaults are etcd's timings (an election timeout from 1000 to
//! 2000 ms, a heartbeat every 100 ms) with PreVote and CheckQuorum on.
//! The node's election timeouts come from QUORATE_SEED and the shop's name.
//! Chapter 5: `--prefer SHOP` draws that shop's election timeouts from
//! half the shortest to just below it, so it stands first and the leader
//! starts there; `--writes MS` has a customer at each shop write every MS
//! ms, from 2 s after the start to 2 s before the end (ledger::writes).

use super::Msg;
use super::ledger::writes;
use super::node::{Liveness, Raft, Timing};
use crate::rng::Stream;
use crate::scenario::{range, seed_from_env};
use crate::udp::{Plan, run, wall};

fn on_off(flag: &str, v: &str) -> Result<bool, String> {
    match v {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("{flag} {v}: say on or off")),
    }
}

/// `quorate raft ...`
pub fn main(args: &[String]) -> Result<(), String> {
    let mut timing = Timing::ETCD;
    let mut liveness = Liveness::BOTH;
    let mut start_at = wall() + 1000;
    let mut until = 10_000;
    let mut prefer = None;
    let mut every = None;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it.next().ok_or(format!("{flag} needs a value"))?;
        let num = |s: &str| {
            s.parse::<u64>().map_err(|_| format!("{s:?}: not a number"))
        };
        match flag.as_str() {
            "--start-at" => {
                start_at = match value.strip_prefix("now+") {
                    Some(ms) => wall() + num(ms)?,
                    None => num(value)?,
                }
            }
            "--until" => until = num(value)? * 1000,
            "--timeout" => timing.election = range(value)?,
            "--heartbeat" => timing.heartbeat = num(value)?.max(1),
            "--prevote" => liveness.prevote = on_off(flag, value)?,
            "--check-quorum" => liveness.check_quorum = on_off(flag, value)?,
            "--prefer" => prefer = Some(value.clone()),
            "--writes" => every = Some(num(value)?.max(1)),
            _ => return Err(format!("no option {flag}")),
        }
    }
    if timing.election.0 == 0 {
        return Err("--timeout: the shortest timeout must be above 0".into());
    }
    let seed = seed_from_env();
    let customers = match every {
        Some(ms) => {
            let all = crate::udp::peers(
                &std::env::var("QUORATE_PEERS").unwrap_or_default(),
            )?;
            let all: Vec<String> = all.keys().cloned().collect();
            writes(&all, ms, 2_000, until.saturating_sub(2_000))
        }
        None => Vec::new(),
    };
    let plan = Plan {
        start_at,
        until,
        customers,
        hide: Msg::is_heartbeat,
        changes: false,
    };
    eprintln!(
        "quorate raft: election timeout {}..{} ms, heartbeat {} ms, {}",
        timing.election.0,
        timing.election.1,
        timing.heartbeat,
        liveness.name()
    );
    run(
        |me, all| {
            let rng = Stream::new(&seed, &format!("timeout/{me}"));
            let mut t = timing;
            if prefer.as_deref() == Some(me) {
                t = t.preferred();
            }
            Raft::new(me, all, t, liveness, rng)
        },
        plan,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_options_are_refused() {
        let s =
            |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(main(&s(&["--prevote", "maybe"])).is_err());
        assert!(main(&s(&["--timeout", "0..0"])).is_err());
        assert!(main(&s(&["--timeout"])).is_err());
        assert!(main(&s(&["--until", "soon"])).is_err());
        assert!(main(&s(&["--frobnicate", "1"])).is_err());
    }
}
