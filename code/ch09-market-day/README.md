# Chapter 9: Market day

This folder holds `run.sh`, which makes every output chapter 9 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch09-*.txt`. It also holds `world-run.sh`, the optional world-lab session of §9.8. The
chapter's code is in `code/quorate/src/leaderless/`:

- `epaxos.rs`: EPaxos\*, with its fast and slow paths, execution by strongly connected components, and recovery with
  validation;
- `accord.rs`: the Accord-style sketch, with timestamps from chapter 2's hybrid clock, a fast quorum of 4 of 5, the
  slow path and an optional reorder buffer, but no recovery;
- `scenarios.rs`: `market`, `market-accord`, `market-crash`, `market-recover` and `market-far`;
- `hunt.rs`: chapter 8's hunt for five shops on EPaxos\*, with the planted bugs `agree-anyway` and `no-validation`;
- `net.rs`: `quorate epaxos` and `quorate accord` over chapter 3's UDP driver;
- `mod.rs`: the shops, their places, keys and the customers' writes.

`src/bin/quorate-epaxos-kv.rs` is the Maelstrom node. The by-hand numbers are in `code/check/src/byhand/ch09.rs`, the
quiz in `code/quiz/ch09.txt` and `code/quiz/part4-review.txt`.

After `git checkout ch09`, build again before anything else, from the `code` folder:

```
cargo build -q --release
(cd check && cargo build -q --release)
```

Chapter 9 needs the lab for Maelstrom, fetched once with `sh code/lab/fetch.sh` from the top of the clone. `run.sh`
uses no ports. To make every output at once, from the top of the clone (about 5 minutes):

```
sh code/ch09-market-day/run.sh
```

The simulator's runs are exact for the seed `swaledale`; the hunt's runs are exact for the seeds on their command line
(the hunt does not read `QUORATE_SEED`). Measured and recorded: the hunt's speed and Maelstrom's three runs, whose
verdicts are listed as they came.

The steps below are the same runs, one at a time. Stand in the `code` folder.

# Step 1 (§9.2 to §9.4): the fast path, the slow path and a tangle

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario market
```

Ruth's write commits on the fast path in 120 ms; Tom's and Alan's writes to key 0 go slow, depend on each other and
run in name order at every shop. Saved as `results/raw/ch09-market.txt`.

# Step 2 (§9.5): a crashed command leader, and why recovery validates

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario market-crash
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario market-recover
```

Saved as `results/raw/ch09-market-crash.txt` and `ch09-market-recover.txt`.

# Step 3 (§9.6): the Accord-style protocol

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario market-accord
```

Without a reorder buffer, then with one of 70 ms. Saved as `results/raw/ch09-market-accord.txt`.

# Step 4 (§9.7): the hunt and Maelstrom

```
cargo run -q --release -- hunt --protocol epaxos --seeds 1..1000
cargo run -q --release -- hunt --protocol epaxos --seeds 1..300 --plant agree-anyway
cargo run -q --release -- hunt --protocol epaxos --seeds 5001..6000 --plant no-validation
cargo run -q --release -- hunt --protocol epaxos --seed 5175 --plant no-validation
sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-epaxos-kv --node-count 5 --concurrency 2n --rate 50 --time-limit 30 --nemesis partition --nemesis-interval 3
cargo run -q --release -- lincheck lab/out/maelstrom/store/lin-kv/latest/history.txt
```

Saved as `results/raw/ch09-hunt*.txt`, `ch09-seed-*.txt` and `ch09-lin-kv.txt`.

# Step 5 (§9.8): market day across the world

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario market-far
```

Raft with its leader in London, EPaxos\* and the Accord-style protocol on the world lab's round trips, with no key
shared, half the writes on key 0 and all of them. Saved as `results/raw/ch09-market-far.txt`.

The real machines (optional; needs the world lab, Appendix: the world lab, about 10 minutes and under 2 cents), from
the top of the clone:

```
sh code/ch09-market-day/world-run.sh
```

It makes five machines, runs Raft, EPaxos\* and the Accord-style protocol for 26 seconds each, and deletes everything;
the script ends with `down` whatever happens. Saved as `results/raw/ch09-world-*.txt`; the numbers are measured.
