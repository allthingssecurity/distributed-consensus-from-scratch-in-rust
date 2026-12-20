//! quorate: "having a quorum present", the condition every decision in
//! this book waits for.
//!
//! The library the book "Distributed Consensus from Scratch in Rust" builds,
//! one chapter at a time: a seeded simulator on a pretend clock, clocks
//! that do not agree, gossip and CRDTs, Raft (elections, the log, crash
//! recovery, snapshots, membership change, reads and leases), leaderless
//! agreement and Byzantine agreement. Each protocol is a sans-I/O node: it
//! takes messages and clock ticks in and gives messages and effects out,
//! and never touches a socket or a clock itself. The same node code runs in
//! the simulator, under Maelstrom and over TCP. The standard library only,
//! no other crate, not even behind a feature.
//!
//! Each chapter adds its own modules here. It is learning code: not
//! audited, and never to be used to keep real data.

#![forbid(unsafe_code)]

// chapter 1: the node trait, the seeded simulator and the shops' tills
pub mod node;
pub mod rng;
pub mod scenario;
pub mod sim;
pub mod till;

// chapter 2: the tills' clocks, Lamport's, vector and hybrid clocks
pub mod clock;
pub mod stamp;

// chapter 3: copies without consensus, and the Maelstrom adapter
pub mod copies;
pub mod crdt;
pub mod gossip;
pub mod json;
pub mod maelstrom;
pub mod naive;
pub mod register;
pub mod udp;

// chapter 4: Raft's election, and delays between real places
pub mod raft;
pub mod wan;

// chapter 6: a node's disk (Raft's own crash recovery, snapshots and
// membership change are in raft/)
pub mod disk;

// chapter 7: a linearizability checker (reads and leases are in raft/)
pub mod linearize;

// chapter 8: the hunt, a seed-driven search for broken rules
pub mod hunt;

// chapter 9: market day, leaderless agreement (EPaxos* and Accord-style)
pub mod leaderless;

// chapter 10: shops that may lie (PBFT, chained HotStuff, a DAG), and
// SHA-256 and HMAC copied from an earlier book (vendor/)
pub mod bft;
pub mod vendor;

pub mod quiz;

/// The version `quorate --version` prints: 0.N.0 at tag chNN.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
