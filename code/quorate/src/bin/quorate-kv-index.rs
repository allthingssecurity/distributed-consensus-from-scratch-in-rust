//! Chapter 7: chapter 5's key-value store under Maelstrom's `lin-kv`,
//! the leader answering reads by ReadIndex: one round of heartbeats, no
//! ledger line.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use quorate::node::NodeId;
use quorate::raft::node::{Liveness, Raft, Reads, Timing};
use quorate::rng::Stream;
use quorate::scenario::seed_from_env;

fn make(me: &str, all: &[NodeId]) -> Raft {
    let rng = Stream::new(&seed_from_env(), &format!("timeout/{me}"));
    Raft::new(me, all, Timing::PAPER, Liveness::BOTH, rng)
        .with_reads(Reads::Index)
}

fn main() -> ExitCode {
    quorate::maelstrom::run("quorate-kv-index", make)
}
