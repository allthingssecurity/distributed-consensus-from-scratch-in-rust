# Chapter 7: How many sacks are left?

This folder holds `run.sh`, which makes every output chapter 7 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch07-*.txt`. The chapter's code: `code/quorate/src/linearize.rs` (the Wing and Gong
search with Lowe's cache, readers for the simulator's customers and for Maelstrom's `history.txt`, and `quorate
lincheck`), `src/sim.rs` (the customers' requests and answers, kept for the checker), and in `src/raft/`: `node.rs`
(`Reads`: ledger lines, alone, ReadIndex and lease reads; heartbeat rounds; the lease's two rules), `mod.rs` (the
`round` in AppendEntries and AppendReply), `reads.rs` (the chapter's simulator runs) and `net.rs` (`quorate raft`
gained `--reads`, `--lease`, `--drift` and `--read-every`). `src/udp.rs` now measures time after the common start on
a clock that never goes back. Two new Maelstrom programs: `src/bin/quorate-kv-index.rs` and `quorate-kv-lease.rs`.
The by-hand numbers are in `code/check/src/byhand/ch07.rs`, the quiz in `code/quiz/ch07.txt`.

After `git checkout ch07`, build again before anything else, from the `code` folder:

```
cargo build -q --release
(cd check && cargo build -q --release)
```

Chapter 7 needs the lab for Maelstrom 0.2.4, fetched once with `sh code/lab/fetch.sh` from the top of the clone. It
uses ports 4721 to 4723 on 127.0.0.1 (three `quorate raft` processes, over UDP).

To make every output at once, from the top of the clone (about 9 minutes, most of it Maelstrom):

```
sh code/ch07-how-many-sacks-are-left/run.sh
```

The simulator's runs use the seed `swaledale` and are checked line by line. Everything else is measured and recorded:
Maelstrom's eight `lin-kv` runs (only that the index and lease runs were valid and that both checkers agreed on every
run is checked), the checkers' times, and the three runs on the Mac. `MAELSTROM_TRIES=5` runs the index and lease
stores five times each instead of three.

The steps below are the same runs, one at a time. Stand in the `code` folder.

# Step 1 (§7.1 to §7.5): a stale read, and the two safe reads

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario stale-read
```

Three runs in one: reads answered alone, by ReadIndex, and under a lease; each ends with the checker's verdict. Saved
as `results/raw/ch07-stale-read.txt`; `ch07-refused-replaced-leader.txt` holds Tom's refused reads from the ReadIndex
run.

# Step 2 (§7.4 and §7.5): what a read costs

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario read-cost
```

The shops on the world lab's round trips, three times: ledger, ReadIndex and lease reads. Saved as
`results/raw/ch07-read-cost.txt`.

# Step 3 (§7.6): a till past its bound

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario lease-drift
```

Saved as `results/raw/ch07-lease-drift.txt`.

# Step 4 (§7.2 and §7.3): the checker on Maelstrom's histories

```
sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv-index --node-count 3 --concurrency 2n --rate 50 --time-limit 30 --nemesis partition --nemesis-interval 3
cargo run -q --release -- lincheck lab/out/maelstrom/store/lin-kv/latest/history.txt
```

Use `quorate-naive-kv`, `quorate-kv` or `quorate-kv-lease` in place of `quorate-kv-index` for the others; `--tree`
searches without Lowe's cache. Maelstrom keeps each run under `lab/out/maelstrom/store/lin-kv/`, and `latest` names
the newest. run.sh keeps every run's folder and saves the summary as `results/raw/ch07-lin-kv.txt`.

run.sh also writes §7.2's two small histories (a write overlapping two reads, the reads one after the other and then
overlapping) in the same layout, as `lab/out/ch07/one-after-the-other.txt` and `lab/out/ch07/overlapping.txt`, and
runs the checker on each: `results/raw/ch07-lincheck-overlap.txt` (not linearizable in 4 steps, linearizable in 8).

# Step 5 (§7.4 and §7.5): three processes on the Mac

run.sh starts three `quorate raft` processes on ports 4721 to 4723, once with `--reads ledger`, once with `index` and
once with `lease`, each shop's customer reading every 100 ms, and saves each shop's read waits and the records on
its disk as `results/raw/ch07-udp.txt`.

# Step 6 (§7.6): the by-hand numbers

```
(cd check && cargo run -q --release -- byhand ch07 --answers)
```

Saved as `results/raw/ch07-byhand.txt`.

# Optional (§7.8): three real machines

`sh code/ch07-how-many-sacks-are-left/world-run.sh`, from the top of the clone, with the world lab set up as
`code/lab/README.md` describes. One session of about 10 minutes on three e2-micro machines (London, South Carolina,
Mumbai): round trips, chrony's numbers and the drift worked out from them, ledger, ReadIndex and lease reads, and two
runs with London cut off. It ends with `down` whatever happens. Saved as `results/raw/ch07-world-*.txt`.
