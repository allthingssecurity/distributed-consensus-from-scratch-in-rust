# Chapter 1: Two tills, one sack of flour

This folder holds `run.sh`, which makes every output chapter 1 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch01-*.txt`. The chapter's code lives in `code/quorate/src/`: `node.rs` (the node
trait), `rng.rs` (the seeded random source), `sim.rs` (the simulator), `till.rs` (the tills and the book) and
`scenario.rs` (`quorate sim` and its scenarios). The by-hand numbers are in `code/check/src/byhand/ch01.rs`, the quiz
in `code/quiz/ch01.txt`.

Chapter 1 needs no lab program: no Maelstrom, TLC or etcd, and no fixed port. Every step runs in one terminal.

To make every output at once, from the top of the clone (about 2 seconds once quorate and check are built):

```
sh code/ch01-two-tills-one-sack-of-flour/run.sh
```

The steps below are the same runs, one at a time, as the chapter shows them. Stand in the `code` folder. Each command
sets `QUORATE_SEED=swaledale` on its own line, so the terminal needs no exports.

# Step 1 (§1.4): the morning of the last sack, no faults

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario last-sack
```

Saved as `results/raw/ch01-last-sack.txt`. It does not use the seed's numbers: every message takes 60 ms.

# Step 2 (§1.4): the same numbers by hand (optional)

```
check/target/release/check byhand ch01 --answers
```

Build `check` once first if you have not: `cd check && cargo build --release --locked && cd ..`. Saved as
`results/raw/ch01-byhand.txt`.

# Step 3 (§1.5): Saturday, faults from the seed

```
QUORATE_SEED=swaledale cargo run -q --release -- sim
```

Saved as `results/raw/ch01-saturday.txt`. Run it twice: the lines are the same.

# Step 4 (§1.6): lost, slow or crashed

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario cannot-tell
```

Saved as `results/raw/ch01-cannot-tell.txt`.

# Step 5 (§1.7): the partition

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario cut-off
```

Saved as `results/raw/ch01-cut-off.txt`.

# Step 6 (§1.8, Your turn 2): Saturday with no copies

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --duplicate 0
```

Saved as `results/raw/ch01-saturday-no-copies.txt`.

# Step 7: the quiz

```
cargo run -q --release -- quiz ch01
```

`cargo run -q --release -- sim --list` lists the scenarios; `--lose PERCENT`, `--duplicate PERCENT` and
`--delay MIN..MAX` (milliseconds) replace a scenario's own fault rates.
