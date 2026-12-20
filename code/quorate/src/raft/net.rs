//! `quorate raft`: the election node on a real network, over chapter 3's
//! UDP driver. Each shop is one process; its name, its address and the
//! others' come from `QUORATE_LISTEN` and `QUORATE_PEERS`, as for
//! `quorate gossip`. On the Mac the three shops listen on 127.0.0.1, ports
//! 4721 to 4723; on the world lab, on each machine's own address.
//!
//!   quorate raft --start-at MS --until SECONDS [--timeout MIN..MAX]
//!       [--heartbeat MS] [--prevote on|off] [--check-quorum on|off]
//!       [--prefer SHOP] [--writes MS] [--data DIR] [--shops A,B,C]
//!       [--change MS:SHOP:join|promote|leave:WHO]
//!       [--reads ledger|alone|index|lease] [--lease MS] [--drift MS]
//!       [--read-every MS]
//!
//! The defaults are etcd's timings (an election timeout from 1000 to
//! 2000 ms, a heartbeat every 100 ms) with PreVote and CheckQuorum on.
//! The node's election timeouts come from QUORATE_SEED and the shop's name.
//! Chapter 5: `--prefer SHOP` draws that shop's election timeouts from
//! half the shortest to just below it, so it stands first and the leader
//! starts there; `--writes MS` has a customer at each shop write every MS
//! ms, from 2 s after the start to 2 s before the end (ledger::writes).
//! Chapter 6: `--data DIR` keeps the shop's disk in `DIR/NAME.wal`, synced
//! before every message that depends on it; started again with the same
//! DIR, the shop restarts from it. `--shops A,B,C` names the shops that
//! start as members (the default: every shop in QUORATE_PEERS); any other
//! shop starts outside, never stands, and waits to be added. `--change
//! MS:SHOP:WHAT:WHO` asks SHOP, MS ms after the start, for a change to the
//! shops: `20000:ruth:join:jess`, `30000:ruth:promote:jess` (repeatable).
//! Chapter 7: `--reads ledger|alone|index|lease` says how the leader
//! answers a read (the default: ledger lines); `--lease MS` and `--drift
//! MS` set the lease (default 1000 ms, as etcd's shortest election
//! timeout) and the most a clock may gain or lose over it (default 10
//! ms); `--read-every MS` has a customer at each shop read every MS ms,
//! from 2.5 s after the start to 2 s before the end (reads::reads_at).

use super::ledger::writes;
use super::node::{Liveness, Raft, Reads, Timing};
use super::reads::reads_at;
use super::{Change, Msg};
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
    let mut data = None;
    let mut members: Option<Vec<String>> = None;
    let mut changes = Vec::new();
    let mut reads = "ledger".to_string();
    let mut lease = 1_000;
    let mut drift = 10;
    let mut read_every = None;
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
            "--data" => data = Some(std::path::PathBuf::from(value)),
            "--shops" => {
                let list: Vec<String> = value
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                if list.is_empty() {
                    return Err("--shops: name at least one shop".into());
                }
                members = Some(list);
            }
            "--reads" => reads = value.clone(),
            "--lease" => lease = num(value)?.max(1),
            "--drift" => drift = num(value)?,
            "--read-every" => read_every = Some(num(value)?.max(1)),
            "--change" => {
                let p: Vec<&str> = value.split(':').collect();
                let [at, shop, what, who] = p[..] else {
                    return Err(format!(
                        "--change {value}: not MS:SHOP:WHAT:WHO"
                    ));
                };
                let who = who.to_string();
                let c = match what {
                    "join" => Change::Join(who),
                    "promote" => Change::Promote(who),
                    "leave" => Change::Leave(who),
                    _ => {
                        return Err(format!(
                            "--change {value}: join, promote or leave"
                        ));
                    }
                };
                changes.push((num(at)?, shop.to_string(), Msg::Change(c)));
            }
            _ => return Err(format!("no option {flag}")),
        }
    }
    if timing.election.0 == 0 {
        return Err("--timeout: the shortest timeout must be above 0".into());
    }
    let reads = match reads.as_str() {
        "ledger" => Reads::Ledger,
        "alone" => Reads::Alone,
        "index" => Reads::Index,
        "lease" if drift < lease => Reads::Lease { lease, drift },
        "lease" => return Err("--drift must be below --lease".into()),
        _ => {
            return Err(format!(
                "--reads {reads}: ledger, alone, index or lease"
            ));
        }
    };
    let seed = seed_from_env();
    let peers =
        crate::udp::peers(&std::env::var("QUORATE_PEERS").unwrap_or_default())?;
    let all: Vec<String> = peers.keys().cloned().collect();
    let members = members.unwrap_or(all);
    let mut customers = match every {
        Some(ms) => writes(&members, ms, 2_000, until.saturating_sub(2_000)),
        None => Vec::new(),
    };
    customers.extend(changes);
    if let Some(ms) = read_every {
        let to = until.saturating_sub(2_000);
        customers.extend(reads_at(&members, ms, 2_500, to));
    }
    let plan = Plan {
        start_at,
        until,
        customers,
        hide: Msg::is_heartbeat,
        changes: false,
        data,
    };
    eprintln!(
        "quorate raft: election timeout {}..{} ms, heartbeat {} ms, {}; {}",
        timing.election.0,
        timing.election.1,
        timing.heartbeat,
        liveness.name(),
        reads.name()
    );
    run(
        |me, _| {
            let rng = Stream::new(&seed, &format!("timeout/{me}"));
            let mut t = timing;
            if prefer.as_deref() == Some(me) {
                t = t.preferred();
            }
            Raft::new(me, &members, t, liveness, rng).with_reads(reads)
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
        assert!(main(&s(&["--change", "100:ruth:swap:jess"])).is_err());
        assert!(main(&s(&["--change", "100:ruth"])).is_err());
        assert!(main(&s(&["--shops", ","])).is_err());
        assert!(main(&s(&["--reads", "quickly"])).is_err());
        let wide = ["--reads", "lease", "--lease", "100", "--drift", "100"];
        assert!(main(&s(&wide)).is_err());
    }
}
