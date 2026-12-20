# Chapter 2: Clocks that don't agree

This folder holds `run.sh`, which makes every output chapter 2 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch02-*.txt`. The chapter's code lives in `code/quorate/src/`: `clock.rs` (the tills'
drifting clocks, Lamport clocks, vector clocks and hybrid logical clocks), `stamp.rs` (`Stamped`, which wraps any node
and stamps its messages with every clock), `sim.rs` (each node is now handed its own till's reading, and a till can be
set right) and `scenario.rs` (the `receipts`, `set-back` and `drift` scenarios, and `--clock`). The by-hand numbers
are in `code/check/src/byhand/ch02.rs`, the quiz in `code/quiz/ch02.txt`.

Chapter 2 needs no lab program: no Maelstrom, TLC or etcd, and no port. Every step runs in one terminal.

To make every output at once, from the top of the clone (about 5 seconds once quorate and check are built):

```
sh code/ch02-clocks-that-dont-agree/run.sh
```

The steps below are the same runs, one at a time, as the chapter shows them. Stand in the `code` folder. Each command
sets `QUORATE_SEED=swaledale` on its own line, so the terminal needs no exports. The tills' rates are set by the
scenarios (Ruth's gains 50 ms an hour, Tom's loses 25, Alan's keeps time), not drawn from the seed.

# Step 1 (§2.1): the receipts, with each till's own clock

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario receipts
```

Saved as `results/raw/ch02-receipts.txt`.

# Step 2 (§2.2): three tills' clocks over a week

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario drift
```

Saved as `results/raw/ch02-drift.txt`.

# Step 3 (§2.2 to §2.6): the same numbers by hand (optional)

```
check/target/release/check byhand ch02 --answers
```

Build `check` once first if you have not: `cd check && cargo build --release --locked && cd ..`. Saved as
`results/raw/ch02-byhand.txt`.

# Step 4 (§2.4): Lamport clocks

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario receipts --clock lamport
```

Saved as `results/raw/ch02-lamport.txt`.

# Step 5 (§2.5): vector clocks

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario receipts --clock vector
```

Saved as `results/raw/ch02-vector.txt`. Run it twice: the lines are the same.

# Step 6 (§2.6): Ruth's till set back, with hybrid logical clocks

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario set-back --clock hlc
```

Saved as `results/raw/ch02-set-back.txt`.

# Step 7 (§2.8, Your turn 2): delays from the seed

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario receipts --clock vector --delay 20..300
```

Saved as `results/raw/ch02-delayed.txt`.

# Step 8: the quiz

```
cargo run -q --release -- quiz ch02
```

`--clock till|lamport|vector|hlc` picks the clock a run prints on every message; `till` is the default. It changes
no sale: every clock rides along on every run.
