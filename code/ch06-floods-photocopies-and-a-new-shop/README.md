# Chapter 6: Floods, photocopies and a new shop

This folder holds `run.sh`, which makes every output chapter 6 quotes and checks the exact facts the text states. It
saves them under `results/raw/ch06-*.txt`. The chapter's code: `code/quorate/src/node.rs` (the new `Persist` effect and
`Node::restart`), `src/disk.rs` (the file a shop writes, with `sync_all`, and `quorate fsync`), `src/sim.rs` (each
shop's disk, kept across a crash, and restarts), and in `src/raft/`: `wal.rs` (the records on disk and how they are
read back), `node.rs` (write before reply, restart, snapshots and InstallSnapshot, learners and the two change rules),
`mod.rs` (the new messages and the list of shops), `crash.rs` (the chapter's simulator runs) and `net.rs`
(`quorate raft` gained `--data`, `--shops` and `--change`). The Maelstrom and UDP drivers write the file too. The
by-hand numbers are in `code/check/src/byhand/ch06.rs`, the quiz in `code/quiz/ch06.txt`.

After `git checkout ch06`, build again before anything else, from the `code` folder:

```
cargo build -q --release
(cd check && cargo build -q --release)
```

Chapter 6 needs the lab for Maelstrom 0.2.4 and etcd 3.7.5, fetched once with `sh code/lab/fetch.sh` from the top of
the clone. It uses ports 4721 to 4724 on 127.0.0.1 (four `quorate raft` processes, over UDP), and etcd's 4701 to 4704
and 4711 to 4714.

To make every output at once, from the top of the clone (about 5 minutes, most of it Maelstrom):

```
sh code/ch06-floods-photocopies-and-a-new-shop/run.sh
```

The simulator's runs use the seed `swaledale` and are checked line by line. Everything else is measured and recorded:
the sync times, Maelstrom's five `lin-kv` runs (only that none was invalid is checked), etcd's learner, and the four
processes on the Mac, one of them killed with `kill -9` and started again.

The steps below are the same runs, one at a time. Stand in the `code` folder.

# Step 1 (§6.1 and §6.2): the forgotten vote, and the vote on disk

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario forgot-vote
```

Two runs in one: without a disk, then with. Saved as `results/raw/ch06-forgot-vote.txt`;
`ch06-refused-second-vote.txt` holds Alan's refusal after his restart.

# Step 2 (§6.2): what a sync costs

```
cargo run -q --release -- fsync --records 200 --dir lab/out/ch06/fsync
```

One run prints three lines; without `--dir` the test file, `fsync-test.wal`, goes in the current folder, and it is
deleted at the end. `run.sh` runs it five times and adds each run's medians and the median of the five. Saved as
`results/raw/ch06-fsync.txt`.

# Step 3 (§6.3): the flood

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario flood
```

Saved as `results/raw/ch06-flood.txt`.

# Step 4 (§6.4): the stock-take sheet

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario stock-take
```

Saved as `results/raw/ch06-stock-take.txt`.

# Step 5 (§6.5 and §6.6): Jess joins, and two changes at once

```
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario jess-joins
QUORATE_SEED=swaledale cargo run -q --release -- sim --scenario two-changes
```

Saved as `results/raw/ch06-jess-joins.txt` and `ch06-two-changes.txt`; `ch06-refused-change.txt` and
`ch06-refused-own-term-first.txt` hold the refused changes.

# Step 6 (§6.7): Maelstrom with disks, and etcd's learner

```
QUORATE_DATA="$PWD/lab/out/ch06/disk-1" sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv --node-count 3 --concurrency 2n --rate 50 --time-limit 30 --nemesis partition --nemesis-interval 3
sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv --node-count 3 --time-limit 10 --nemesis kill
```

`QUORATE_DATA` must be a full path (`$PWD` makes one): Maelstrom starts each node in the system's temporary folder,
so a relative path lands there. Use a new, empty folder for each run (`disk-2` next): the adapter adds to the end of
any file it finds. The second is refused by Maelstrom 0.2.4, which offers only the partition nemesis. Saved as
`results/raw/ch06-lin-kv.txt` and `ch06-maelstrom-kill.txt`. etcd's learner:

```
sh lab/etcd-cluster.sh start
lab/bin/etcd/etcdctl --endpoints=127.0.0.1:4701 member add e4 --learner --peer-urls=http://127.0.0.1:4714
lab/bin/etcd/etcdctl --endpoints=127.0.0.1:4701 member list
lab/bin/etcd/etcdctl --endpoints=127.0.0.1:4701 member promote ID
sh lab/etcd-cluster.sh join4
lab/bin/etcd/etcdctl --endpoints=127.0.0.1:4701 member promote ID
sh lab/etcd-cluster.sh stop
```

etcd refuses a member add for its first 5 seconds; wait that long after `start`. ID is the first field of the line
`member list` ends with `true` (the learner); it differs on every run. The first promote, before e4 runs, is refused
(after a long JSON `retrying of unary invoker failed` warning); the second, a few seconds after `join4`, succeeds.
Saved as `results/raw/ch06-etcd-learner.txt`.

# Step 7 (§6.8): four processes and a kill -9

One terminal, from the `code` folder. A common start two seconds ahead; a shell function `shop` that starts one shop
by its port; all four in the background; Tom's process (the one holding UDP port 4722) killed with `kill -9` at 9 s
and started again, with the same command, at 11 s; then wait until all four stop by themselves at 16 s:

```
export QUORATE_SEED=swaledale QUORATE_PEERS=ruth=127.0.0.1:4721,tom=127.0.0.1:4722,alan=127.0.0.1:4723,jess=127.0.0.1:4724
START=$(( $(date +%s) * 1000 + 2000 )); shop() { QUORATE_LISTEN=127.0.0.1:$1 \
  ../target/release/quorate raft --start-at $START --until 16 --prefer ruth --shops ruth,tom,alan \
  --writes 500 --change 4000:ruth:join:jess --change 6000:ruth:promote:jess --data lab/out/ch06/udp-1; }; \
  for p in 4721 4722 4723 4724; do shop $p & done; sleep 11; kill -9 $(lsof -t -i UDP:4722); \
  sleep 2; shop 4722 & wait
```

Use a new `--data` folder for each new run (`udp-2` next); Tom's restart uses the same one, because his file is what
he reads back. `run.sh` does the same, keeps the four traces, and saves the lines that matter, sorted by time, as
`results/raw/ch06-udp.txt`.

# On real machines (optional)

`world-run.sh` makes five small Google Cloud machines, uses four of them (london, us-east, us-west, mumbai) for one
75-second run with Jess joining from us-west and a `kill -9` on Tom's machine, and deletes them all at the end,
whatever happens. About 15 minutes. It needs the world lab set up (appendix-world-lab.md). It saved
`results/raw/ch06-world-*.txt`.

```
sh code/ch06-floods-photocopies-and-a-new-shop/world-run.sh
```
