//! quorate-naive-kv: the naive key-value store (chapter 3) under
//! Maelstrom, for its `lin-kv` workload. It is built to fail there.

#![forbid(unsafe_code)]

use quorate::naive::NaiveStore;

fn main() -> std::process::ExitCode {
    quorate::maelstrom::run("quorate-naive-kv", NaiveStore::new)
}
