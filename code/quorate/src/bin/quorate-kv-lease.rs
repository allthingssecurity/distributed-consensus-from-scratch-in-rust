//! Chapter 7: chapter 5's key-value store under Maelstrom's `lin-kv`,
//! the leader answering reads alone while its lease lasts (LeaseGuard).
//! Maelstrom runs every node on one computer, on one clock, so the
//! clocks drift no more than the 3 ms the lease allows for.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use quorate::node::NodeId;
use quorate::raft::node::{Liveness, Raft, Reads, Timing};
use quorate::rng::Stream;
use quorate::scenario::seed_from_env;

/// The lease: the longest election timeout; the drift it allows for.
const LEASE: Reads = Reads::Lease {
    lease: 300,
    drift: 3,
};

fn make(me: &str, all: &[NodeId]) -> Raft {
    let rng = Stream::new(&seed_from_env(), &format!("timeout/{me}"));
    Raft::new(me, all, Timing::PAPER, Liveness::BOTH, rng).with_reads(LEASE)
}

fn main() -> ExitCode {
    quorate::maelstrom::run("quorate-kv-lease", make)
}
