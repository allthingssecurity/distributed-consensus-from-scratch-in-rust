# Chapter 3: Copies without consensus

This folder holds `run.sh`, which makes every output chapter 3 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch03-*.txt`. The chapter's code lives in `code/quorate/src/`: `gossip.rs` (slips spread
by gossip), `crdt.rs` (the grow-only counter), `register.rs` (one count read and written through quorums, merged by
last-writer-wins), `naive.rs` (the naive key-value store, built to fail), `copies.rs` (the chapter's scenarios),
`json.rs` and `maelstrom.rs` (the Maelstrom adapter), `udp.rs` (`quorate gossip`, the gossip node over UDP) and the
three Maelstrom programs in `src/bin/`. The by-hand numbers are in `code/check/src/byhand/ch03.rs`, the quiz in
`code/quiz/ch03.txt`.

Chapter 3 needs the lab: Maelstrom and its Java runtime, fetched once with `sh code/lab/fetch.sh` from the top of the
clone. It uses three ports, 4721 to 4723 on 127.0.0.1 (the gossip node over UDP), and 4780 for `maelstrom serve`.

After `git checkout ch03`, build quorate and `check` again, from `code/`: `cargo build -q --release`, then
`cargo build --release --locked` in `check/`. The first also builds the three programs Maelstrom runs
(`quorate-broadcast`, `quorate-counter`, `quorate-naive-kv`).

To make every output at once, from the top of the clone (about 8 minutes, most of it Maelstrom):

```
sh code/ch03-copies-without-consensus/run.sh
```

Maelstrom's runs are not seeded: their counts differ from run to run, and `run.sh` checks only their verdicts. The
naive store on three nodes is run three times with no nemesis (`LIN_KV_3_TRIES`, default 3) and three times with the
partition nemesis (`PARTITION_TRIES`, default 3); each try's verdict is noted at the top of its results file. With no
nemesis the verdict depends on timing, so it is recorded, never checked. With the nemesis at least one try must be
caught. The book's results came from `LIN_KV_3_TRIES=10 sh code/ch03-copies-without-consensus/run.sh`.

The steps below are the same runs, one at a time. Stand in the `code` folder.

# Step 1 (§3.2): gossip in the simulator

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario gossip
```

Saved as `results/raw/ch03-gossip.txt`.

# Step 2 (§3.3): the broadcast workload

```
cargo build --release
sh lab/maelstrom.sh test -w broadcast --bin ../target/release/quorate-broadcast --node-count 3 --time-limit 20 --rate 10 --nemesis partition
```

Saved as `results/raw/ch03-maelstrom-broadcast.txt`. `sh lab/maelstrom.sh serve -b 127.0.0.1 -p 4780` shows every
run's history in a browser at http://127.0.0.1:4780/ until Ctrl-C.

# Step 3 (§3.4): the grow-only counter

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario counter
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario returned-sack
sh lab/maelstrom.sh test -w g-counter --bin ../target/release/quorate-counter --node-count 3 --rate 100 --time-limit 20 --nemesis partition
```

Saved as `results/raw/ch03-counter.txt`, `ch03-refused-returned-sack.txt` and `ch03-maelstrom-g-counter.txt`.

# Step 4 (§3.5 and §3.6): quorums and last-writer-wins

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario quorum
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario sunday
```

Saved as `results/raw/ch03-quorum.txt` and `ch03-sunday.txt`.

# Step 5 (§3.7): the naive store

```
cargo run -q --release --bin quorate-naive-kv < ch03-copies-without-consensus/by-hand.txt
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario naive-store
sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-naive-kv --node-count 1 --concurrency 2n --rate 50 --time-limit 30
sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-naive-kv --node-count 3 --concurrency 2n --rate 50 --time-limit 30
sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-naive-kv --node-count 3 --concurrency 2n --rate 50 --time-limit 30 --nemesis partition --nemesis-interval 3
```

Saved as `results/raw/ch03-by-hand.txt`, `ch03-naive-store.txt` and `ch03-maelstrom-lin-kv-1.txt`,
`-3-tries.txt` and `-partition.txt`. The one-node run ends "Everything looks good!". The three-node run with no
nemesis may end either way: a copy still on its way when the next request for that key reaches another node is
enough for the checker to catch the store. The partitioned run ends "Analysis invalid!" (exit status 1).

# Step 6 (§3.8): gossip over UDP

One terminal, the three shops started together in the background, two seconds ahead (`START`, milliseconds since
1970); they stop by themselves 3 seconds after the start, and `wait` returns:

```
export QUORATE_PEERS=ruth=127.0.0.1:4721,tom=127.0.0.1:4722,alan=127.0.0.1:4723
START=$(( $(date +%s) * 1000 + 2000 )); for n in 1 2 3; do QUORATE_LISTEN=127.0.0.1:472$n ../target/release/quorate gossip --start-at $START --until 3 --slip ruth:1:200 --slip alan:2:1000 & done; wait
```

`run.sh` does the same and saves `results/raw/ch03-udp.txt`.

# On real machines (optional)

`world-run.sh` runs the same node on three small Google Cloud machines, london, us-east and mumbai, with a real cut
and heal, and deletes them at the end, from a trap too if a step fails (Appendix, "The world lab", A.9, which also
gives the cut and heal schedule; the session of 2026-12-20 took 5 minutes and under one cent). It saved
`results/raw/ch03-world-*.txt`. You never need it to follow the chapter.

# By hand and the quiz

```
check/target/release/check byhand ch03 --answers
cargo run -q --release -- quiz ch03
```
