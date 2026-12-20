# Chapter 8: Finding the bug before the customers do

This folder holds `run.sh`, which makes every output chapter 8 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch08-*.txt`. The chapter's code: `code/quorate/src/hunt.rs` (the hunt: a fault schedule
from each seed, the four rules after every event, chapter 7's checker at the end, a leader within 3 seconds of the
faults stopping, shrinking, and the two planted bugs, `vote-twice` and `prevote-gap`, in a wrapper round the shop),
`src/sim.rs` (`next`, one event at a time; `set_faults`; `quiet`), and in `src/raft/`: `node.rs` (a refused pre-vote
carries the refuser's term, and a refusal from a later term is taken) and `mod.rs` (how a refused `PreVoteReply`
prints). The TLA+ spec of the election is in `tla/` (`Election.tla`, with `Election.cfg` and `ElectionVoteTwice.cfg`);
`raft-tla/` holds the bounds for Ongaro's raft.tla and the script that fetches it. The by-hand numbers are in
`code/check/src/byhand/ch08.rs`, the quiz in `code/quiz/ch08.txt`.

After `git checkout ch08`, build again before anything else, from the `code` folder:

```
cargo build -q --release
(cd check && cargo build -q --release)
```

Chapter 8 needs the lab for TLC, fetched once with `sh code/lab/fetch.sh` from the top of the clone, and the network
once, for `raft-tla/fetch-raft-tla.sh`. It uses no ports.

To make every output at once, from the top of the clone (about 3 minutes):

```
sh code/ch08-finding-the-bug-before-the-customers-do/run.sh
```

The hunt's runs are exact: its seeds are the numbers on its command line (it does not read `QUORATE_SEED`), and every
count, trace line and shrunk schedule is checked. TLC's state counts, depth and verdicts for `Election.tla` are exact
and checked. Measured and recorded: the hunt's speed, TLC's times, the pair of shops in TLC's counterexample (which of
TLC's two workers gets there first), and both runs of raft.tla.

The steps below are the same runs, one at a time. Stand in the `code` folder.

# Step 1 (§8.3): chapter 7's PreVote over 5,000 seeds

```
cargo run -q --release -- hunt --seeds 1..5000 --plant prevote-gap
cargo run -q --release -- hunt --seed 228 --plant prevote-gap
cargo run -q --release -- hunt --seed 228 --keep 1,2,3,5,7,8,11 --plant prevote-gap --trace 6100..6210
```

Fourteen seeds stall, the first 228; the second command shrinks its schedule, the third prints the stall. Saved as
`results/raw/ch08-hunt-gap.txt`, `ch08-seed-228-gap.txt` and `ch08-stall-trace.txt`.

# Step 2 (§8.4): the fix

```
cargo run -q --release -- hunt --seed 228 --keep 1,2,3,5,7,8,11 --trace 6270..6500
cargo run -q --release -- hunt --seeds 1..5000
```

Saved as `results/raw/ch08-fixed-trace.txt` and `ch08-hunt.txt`; `ch08-fixed-228.txt` is the first without its trace.

# Step 3 (§8.5): a planted bug

```
cargo run -q --release -- hunt --seeds 1..500 --plant vote-twice
cargo run -q --release -- hunt --seed 3 --plant vote-twice
```

Saved as `results/raw/ch08-hunt-twice.txt` and `ch08-seed-3-twice.txt`; `ch08-twice-trace.txt` is the shrunk run's
trace from t=0.300 to t=0.400:

```
cargo run -q --release -- hunt --seed 3 --keep 2 --plant vote-twice --trace 300..400
```

A `replay:` line that a hunt prints names the program as `quorate hunt`; from `code`, type it as `cargo run -q
--release -- hunt ...`. `--trace FROM..TO` (simulated milliseconds) prints the run's trace between those times.

# Step 4 (§8.2): how fast

`run.sh` times `hunt --seeds 1..1000` five times: `results/raw/ch08-hunt-speed.txt` (measured).

# Step 5 (§8.6 and §8.7): TLC on the book's spec

From `code/ch08-finding-the-bug-before-the-customers-do/tla`:

```
sh ../../lab/tlc.sh -config Election.cfg Election.tla
sh ../../lab/tlc.sh -config ElectionVoteTwice.cfg Election.tla
```

Saved as `results/raw/ch08-tlc-election.txt` (48,393 distinct states, no error) and `ch08-tlc-vote-twice.txt` (a
9-state trace, exit status 12).

# Step 6 (§8.8): Ongaro's raft.tla

From the `code` folder: fetch raft.tla once (it needs the network), go to the folder the script filled, and run TLC
there:

```
sh ch08-finding-the-bug-before-the-customers-do/raft-tla/fetch-raft-tla.sh
cd lab/out/ch08/raft-tla
sh ../../../tlc.sh -config MCraft.cfg MCraft.tla -simulate num=1000 -depth 60 -seed 1
```

`run.sh` also starts a full check and stops it after 75 seconds; both are in `results/raw/ch08-raft-tla.txt`. A full
check leaves TLC's `states/` folder in `code/lab/out/ch08/tlc/` (about 120 MB after 75 seconds): `run.sh` deletes it.

# Your turn 8.Y3

```
cargo run -q --release -- hunt --seeds 5001..6000 --plant prevote-gap
```

Saved as `results/raw/ch08-hunt-more.txt`.
