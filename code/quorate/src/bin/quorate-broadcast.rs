//! quorate-broadcast: the gossip node (chapter 3) under Maelstrom, for its
//! `broadcast` workload. Maelstrom starts one copy per node.

#![forbid(unsafe_code)]

use quorate::copies::EVERY;
use quorate::gossip::Gossip;

fn main() -> std::process::ExitCode {
    quorate::maelstrom::run("quorate-broadcast", |me, all| {
        Gossip::new(me, all, EVERY)
    })
}
