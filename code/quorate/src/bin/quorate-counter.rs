//! quorate-counter: the grow-only counter (chapter 3) under Maelstrom, for
//! its `g-counter` workload. Maelstrom starts one copy per node.

#![forbid(unsafe_code)]

use quorate::copies::EVERY;
use quorate::crdt::Counter;

fn main() -> std::process::ExitCode {
    quorate::maelstrom::run("quorate-counter", |me, all| {
        Counter::new(me, all, EVERY)
    })
}
