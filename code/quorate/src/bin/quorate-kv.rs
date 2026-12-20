//! Chapter 5: the Raft key-value store under Maelstrom's `lin-kv`
//! workload. A customer may ask any node: a follower passes the request
//! on to the leader, and answers when the leader tells it the line is
//! committed. Election timeouts come from QUORATE_SEED and the node's name.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use quorate::node::NodeId;
use quorate::raft::node::{Liveness, Raft, Timing};
use quorate::rng::Stream;
use quorate::scenario::seed_from_env;

fn make(me: &str, all: &[NodeId]) -> Raft {
    let rng = Stream::new(&seed_from_env(), &format!("timeout/{me}"));
    Raft::new(me, all, Timing::PAPER, Liveness::BOTH, rng)
}

fn main() -> ExitCode {
    quorate::maelstrom::run("quorate-kv", make)
}
