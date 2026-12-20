//! Chapter 9: the key-value store on EPaxos* under Maelstrom's `lin-kv`
//! workload. Any node takes a customer's request and leads it; there is
//! no leader to find. Each node's recovery draws come from QUORATE_SEED
//! and the node's name.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use quorate::leaderless::epaxos::{EPaxos, Timing};
use quorate::node::NodeId;
use quorate::rng::Stream;
use quorate::scenario::seed_from_env;

fn make(me: &str, all: &[NodeId]) -> EPaxos {
    let rng = Stream::new(&seed_from_env(), &format!("recover/{me}"));
    EPaxos::new(me, all, Timing::NEAR, rng)
}

fn main() -> ExitCode {
    quorate::maelstrom::run("quorate-epaxos-kv", make)
}
