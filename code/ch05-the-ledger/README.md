# Chapter 5: The ledger

This folder holds `run.sh`, which makes every output chapter 5 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch05-*.txt`. The chapter's code lives in `code/quorate/src/raft/`: `node.rs` (the Raft
node, now with AppendEntries, the consistency check, next_index and match_index, the commit rule, the blank line a new
leader writes, and the customers' requests), `kv.rs` (the key-value store the committed lines build), `mod.rs` (the
messages, as text and as JSON), `ledger.rs` (the chapter's simulator runs) and `net.rs` (`quorate raft`, which gained
`--prefer` and `--writes`). `src/bin/quorate-kv.rs` is the same node as a Maelstrom program. The by-hand numbers are in
`code/check/src/byhand/ch05.rs`, the quiz in `code/quiz/ch05.txt`.

After `git checkout ch05`, build again before anything else, from the `code` folder:

```
cargo build -q --release
(cd check && cargo build -q --release)
```

Chapter 5 needs the lab for Maelstrom 0.2.4, fetched once with `sh code/lab/fetch.sh` from the top of the clone. It
uses ports 4721 to 4723 on 127.0.0.1 (three `quorate raft` processes, over UDP).

To make every output at once, from the top of the clone (about 6 minutes, most of it Maelstrom):

```
sh code/ch05-the-ledger/run.sh
```

The simulator's runs use the seed `swaledale` and are checked line by line. Maelstrom's runs choose their own timing
and partitions: `run.sh` runs `lin-kv` 5 times (`MAELSTROM_TRIES=10` for more), records every verdict, and checks only
that none was invalid. The three processes on the Mac are timed; their waits differ from run to run.

The steps below are the same runs, one at a time. Stand in the `code` folder.

# Step 1 (§5.2 and §5.7): lines, commits and customers

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario append
```

Saved as `results/raw/ch05-append.txt`.

# Step 2 (§5.3 and §5.6): the consistency check and the repair

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario repair
```

Saved as `results/raw/ch05-repair.txt`; `ch05-refused-mismatch.txt` holds Tom's refusal and the repair.

# Step 3 (§5.5): Figure 8 on three shops

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario figure-8
```

Saved as `results/raw/ch05-figure-8.txt`; `ch05-refused-own-term.txt` holds the line Ruth does not count.

# Step 4 (§5.8): Maelstrom's lin-kv

```
cargo build -q --release
sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv --node-count 3 --concurrency 2n --rate 50 --time-limit 30 --nemesis partition --nemesis-interval 3
```

About 45 seconds a run. Maelstrom prints its verdict last and exits 0 (valid), 1 (invalid) or 2 (unknown). Saved,
five runs, as `results/raw/ch05-lin-kv.txt`. `:count` is the number of requests Maelstrom's customers sent; `--rate`
is only the most it aims for, so the count is far below 50 × 30 and differs on every run.

The same with no nemesis, the run chapter 3's naive store failed 3 times in 10:

```
sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv --node-count 3 --concurrency 2n --rate 50 --time-limit 30
```

`run.sh` runs it three times (`LIN_KV_QUIET_TRIES=10` for ten, as the book's file has). Saved as
`results/raw/ch05-lin-kv-no-nemesis.txt`.

# Step 5 (§5.9): writes across the world

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario far-writes
```

Saved as `results/raw/ch05-far-writes.txt`. On the Mac, three terminals, the same START in all three (or
`--start-at now+3000`, typed within a second in all three, as in chapter 4):

```
export QUORATE_SEED=swaledale QUORATE_PEERS=ruth=127.0.0.1:4721,tom=127.0.0.1:4722,alan=127.0.0.1:4723
QUORATE_LISTEN=127.0.0.1:4721 cargo run -q --release -- raft --start-at START --until 12 --prefer ruth --writes 1000
QUORATE_LISTEN=127.0.0.1:4722 cargo run -q --release -- raft --start-at START --until 12 --prefer ruth --writes 1000
QUORATE_LISTEN=127.0.0.1:4723 cargo run -q --release -- raft --start-at START --until 12 --prefer ruth --writes 1000
```

Saved as `results/raw/ch05-udp.txt`.

# On real machines (optional)

`world-run.sh` runs `quorate raft` on three small Google Cloud machines (london, us-east, mumbai) for about 8 minutes
and deletes them at the end, whatever happens. It needs the world lab set up (appendix-world-lab.md). It saved
`results/raw/ch05-world-*.txt`.

```
sh code/ch05-the-ledger/world-run.sh
```
