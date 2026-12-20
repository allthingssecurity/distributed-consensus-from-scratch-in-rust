# Chapter 10: Gary fiddles the ledger

This folder holds `run.sh`, which makes every output chapter 10 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch10-*.txt`. The chapter's code is in `code/quorate/src/bft/`:

- `auth.rs`: the pair keys drawn from the seed, the tag (HMAC-SHA-256) and its check;
- `pbft.rs`: PBFT's normal case for four shops, with every check §10.3 names and no view change;
- `liar.rs`: the wrapper that makes Gary's shop lie, from a script or from the seed;
- `hotstuff.rs`: chained HotStuff's lock and three-chain commit, votes sent to every shop;
- `dag.rs`: a small DAG with Bracha's reliable broadcast and Bullshark-style anchors;
- `scenarios.rs`: `ledger`, `gary-lies`, `chain` and `dag`;
- `hunt.rs`: chapter 8's hunt for PBFT with a liar, and the planted bug `quorum-2f`.

`code/quorate/src/vendor/` holds SHA-256 and HMAC, copied from an earlier book by the same author (DECISIONS.md). The
by-hand numbers are in `code/check/src/byhand/ch10.rs`, the quiz in `code/quiz/ch10.txt`.

After `git checkout ch10`, build again before anything else, from the `code` folder:

```
cargo build -q --release
(cd check && cargo build -q --release)
```

Chapter 10 needs no lab, no Java and no ports: every run is the seeded simulator. To make every output at once, from
the top of the clone (about a minute):

```
sh code/ch10-gary-fiddles-the-ledger/run.sh
```

The simulator's runs are exact for the seed `swaledale`; the hunt's runs are exact for the seeds on their command line
(the hunt does not read `QUORATE_SEED`). Measured and recorded: the hunt's speed.

The steps below are the same runs, one at a time. Stand in the `code` folder.

# Step 1 (§10.2, §10.3): PBFT's normal case, and Gary's lies

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario ledger
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario gary-lies
```

The first writes one line in 240 ms with 25 messages. In the second Gary is the primary and lies three ways; Ruth
refuses a second pre-prepare, Alan a commit whose tag does not check, and Jess's line 1 stays blank. Saved as
`results/raw/ch10-ledger.txt`, `ch10-gary-lies.txt`, `ch10-refused-second.txt` and `ch10-refused-tag.txt`.

# Step 2 (§10.4): the hunt with a liar

```
cargo run -q --release -- hunt --protocol pbft --seeds 1..1000
cargo run -q --release -- hunt --protocol pbft --seeds 1..1000 --plant quorum-2f
cargo run -q --release -- hunt --protocol pbft --seed 1 --plant quorum-2f
cargo run -q --release -- hunt --protocol pbft --seed 1 --keep '' --plant quorum-2f --trace 3583..3606
```

No rule breaks without the plant; with it, 149 seeds break agreement, all with Gary as the primary. Saved as
`results/raw/ch10-hunt*.txt` and `ch10-seed-1-2f*.txt`.

# Step 3 (§10.5): HotStuff's chain

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario chain
```

Gary keeps back his proposal in view 4; b2, b3 and b5 commit together at 1.220. Saved as `results/raw/ch10-chain.txt`.

# Step 4 (§10.6): the DAG

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario dag
```

Jess refuses Gary's second round-1 block; every shop orders the same blocks. Saved as `results/raw/ch10-dag.txt`.
