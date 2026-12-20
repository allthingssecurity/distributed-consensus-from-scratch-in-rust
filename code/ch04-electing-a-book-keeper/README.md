# Chapter 4: Electing a book-keeper

This folder holds `run.sh`, which makes every output chapter 4 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch04-*.txt`. The chapter's code lives in `code/quorate/src/raft/`: `node.rs` (the Raft
node: terms, votes, the up-to-date rule, randomised election timeouts, PreVote and CheckQuorum), `mod.rs` (its
messages, as text and as JSON), `scenarios.rs` (the chapter's simulator runs) and `net.rs` (`quorate raft`, the node
over chapter 3's UDP driver, `udp.rs`). `wan.rs` gives the simulator the world lab's measured round trips, and
`sim.rs` gained one-way cuts and hidden heartbeats. The by-hand numbers are in `code/check/src/byhand/ch04.rs`, the
quiz in `code/quiz/ch04.txt`.

After `git checkout ch04`, build again before anything else, from the `code` folder:

```
cargo build -q --release
(cd check && cargo build -q --release)
```

Chapter 4 needs the lab for etcd 3.7.5, fetched once with `sh code/lab/fetch.sh` from the top of the clone. It uses
ports 4721 to 4723 on 127.0.0.1 (three `quorate raft` processes, over UDP) and etcd's 4701 to 4703 and 4711 to 4713.

To make every output at once, from the top of the clone (about 2 minutes):

```
sh code/ch04-electing-a-book-keeper/run.sh
```

The simulator's runs use the seed `swaledale` and are checked line by line. The runs on the Mac (`quorate raft` and
etcd) are timed: their leaders and times differ from run to run, and `run.sh` checks only that every round elected a
new leader.

The steps below are the same runs, one at a time. Stand in the `code` folder.

# Step 1 (§4.2 to §4.5): elections in the simulator

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario election
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario election --delay 60..400
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario split-vote
```

Saved as `results/raw/ch04-election.txt`, `ch04-refused-old-term.txt` and `ch04-split-vote.txt`.
`ch04-refused-second-vote.txt` holds the first election's lines up to Tom's win.

# Step 2 (§4.6 and §4.7): PreVote and CheckQuorum

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario rejoin
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario partial
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario isolated
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario one-way
```

Saved as `results/raw/ch04-rejoin.txt` (and its refused vote, `ch04-refused-behind.txt`), `ch04-partial.txt`,
`ch04-isolated.txt` and `ch04-one-way.txt`. Each scenario runs twice: without the addition, then with it.

# Step 3 (§4.8): three processes on this Mac

Three terminals, one shop each. In each, the shared settings first, then that terminal's shop:

```
export QUORATE_SEED=swaledale QUORATE_PEERS=ruth=127.0.0.1:4721,tom=127.0.0.1:4722,alan=127.0.0.1:4723
QUORATE_LISTEN=127.0.0.1:4721 cargo run -q --release -- raft --start-at now+3000 --until 30
QUORATE_LISTEN=127.0.0.1:4722 cargo run -q --release -- raft --start-at now+3000 --until 30
QUORATE_LISTEN=127.0.0.1:4723 cargo run -q --release -- raft --start-at now+3000 --until 30
```

`--start-at now+3000` waits three seconds before the shop's clock starts at `t=0.000`; each shop counts `t` from its
own start, so start the three within a second of each other for their times to line up (a shop that starts late
still joins). `--start-at MS` takes an absolute time instead, in milliseconds since 1970 (`date +%s` prints seconds:
add three zeros). `--until 30` stops each shop 30 seconds after its start. `QUORATE_SEED` seeds the election
timeouts; without it each process picks a seed and prints it (on a line that starts `quorate sim:`). Ctrl-C in the
leader's terminal stops it at once, as `kill -9` would, and the other two elect a new leader. The options `--timeout MIN..MAX`, `--heartbeat MS`, `--prevote on|off`
and `--check-quorum on|off` change the defaults (etcd's: 1000..2000 ms, 100 ms, both on). `run.sh` does the same five
times with `kill -9`, in `results/raw/ch04-udp.txt`, and five times with the paper's 150..300 ms, in
`ch04-udp-paper.txt`.

# Step 4 (§4.9): etcd's election

```
sh lab/etcd-cluster.sh start
sh lab/etcd-cluster.sh status
kill -9 $(cat lab/out/etcd/eN.pid)
grep -h 'became\|elected leader' lab/out/etcd/e*.log
sh lab/etcd-cluster.sh stop
```

N is the leader's member number, from the status line marked `yes` (port 4701 is e1). The `grep` prints JSON lines
with UTC times in `"ts"`; `run.sh` turns them into milliseconds after the kill and also keeps the pre-votes and votes
received. Saved, five times over and
with the times worked out, as `results/raw/ch04-etcd.txt`.

# Step 5 (§4.10): far apart

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario far
```

Saved as `results/raw/ch04-far.txt`. `--timeout MIN..MAX` sets one range for both runs, and `--wan FILE --place
ruth=london,alan=us-east,tom=mumbai` gives a scenario the round trips of another table (the same layout as
`lab/world-rtt.tsv`, or the `lab/out/world/rtt.tsv` your own `world.sh rtt` writes).

# On real machines (optional)

`world-run.sh` runs `quorate raft` on three small Google Cloud machines (london, us-east, mumbai) for about 8 minutes
and deletes them at the end, whatever happens. It needs the world lab set up (appendix-world-lab.md). It saved
`results/raw/ch04-world-*.txt`.

```
sh code/ch04-electing-a-book-keeper/world-run.sh
```
