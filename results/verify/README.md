# Fresh-clone Mac verification, chapters 1 to 10

Date: 2026-12-20. Machine: Apple M4 Pro, 12 cores, 48 GiB, macOS 27.2.1 (arm64). Rust: rustc 1.100.1 (20ddd0171
2026-11-25), from `code/rust-toolchain.toml`. Seed: `QUORATE_SEED=swaledale` for each run.sh (`code/lab/env.sh`);
unset for `cargo test`, quorate-check, the quiz and check. Linux was not run (DECISIONS.md). Times are wall-clock,
measured on one machine with other programs running (another agent was working in the main checkout); a reader's will
differ.

## How

- A fresh `git clone` of main into a scratch folder in the home folder (no `target/`, no `code/lab/cache/` or `bin/`),
  then "Before you start" as written, then `git checkout chNN` for each tag in order, ch01 to ch10. The tags were not
  moved; nothing tracked in the clone was edited.
- Each chapter: the rebuild steps of "After each `git checkout`" (`cargo build -q --release` in `code/`, `cargo build
  --release --locked` in `code/check`), then `RESULTS=<scratch>/results sh code/chNN-slug/run.sh`, so the book's
  `results/raw` was never rewritten; then `cargo test --release`, `sh code/tools/quorate-check.sh`, `cargo run -q
  --release -- quiz chNN --key` and `code/check/target/release/check byhand chNN --answers`, diffed against the tag's
  `results/raw/chNN-byhand.txt`. Every command ran under `nice -n 19`, cargo with `-j 2`, one chapter and one JVM at a
  time; a failed command would have been rerun once (none failed).
- The saved outputs were compared with the tag's `results/raw/chNN-*.txt` after their header lines, first as they are,
  then with times, dates, ephemeral ports and pids masked; every file still different is named and explained in its
  `chNN-mac.txt`.
- Before each run.sh the fixed ports (4701-4704, 4711-4714, 4721-4725, 4731-4735, 4780, 4791-4800) were checked free
  (they always were); after each chapter no quorate, etcd, Maelstrom or TLC process of the clone was left and the ports
  were free.
- No `world-run.sh` or `world.sh` was run (no cloud). The etcd and TLC steps inside the chapters' run.sh were run.

## The lab and "Before you start"

- `cd code && cargo run -q --release -- --version` at ch01: `quorate 0.1.0` (2 s; Rust 1.100.1 was already installed
  through rustup, so nothing was downloaded). `cd check && cargo build --release --locked`: under 1 s.
- `sh code/lab/fetch.sh` from an empty cache: 27 s (the book: 5 min 35 s on the author's network). It downloaded the
  four files, printed `SHA-256 ok` for each (maelstrom.tar.bz2, tla2tools.jar, the Temurin JRE, etcd), and the same
  versions as the book: `OpenJDK Runtime Environment Temurin-25.0.5.1+2 (build 25.0.5.1+2-LTS)`, `Maelstrom 0.2.4 (75 MB
  jar)`, `TLC2 Version 2026.12.16.022133 (rev: 7c00e6c)`, `etcd Version: 3.7.5`. Its last line said `161M in
  code/lab/cache, 327M in code/lab/bin` (the book: 146M and 327M). The four files have the book's byte sizes; a few
  minutes later `du` gave 145M for the same cache (with chapter 8's raft.tla in it), so the 161M was disk space macOS
  had set aside for the freshly written files. Nothing was written outside the clone.
- The smoke test as "Before you start" gives it, at ch01: Maelstrom's echo run `:valid? true`, "Everything looks good!",
  25 operations all ok (the book: 36; measured), 27 s; the three stderr lines the text shows. TLC on
  `lab/smoke/Sacks.tla`: "Model checking completed. No error has been found.", 8 states generated, 4 distinct, depth 4,
  2 s. etcd: `start` 3 s, three members in term 2 at index 11, `put flour 12` then `get flour` from the second member
  answered `12`, `stop` 7 s. e2 was the leader (e1 in the book; the text says it will differ); the member IDs were the
  book's.

## Results

| Chapter | run.sh at the tag | cargo test --release | quorate-check | quiz --key | byhand | Time |
|---|---|---|---|---|---|---|
| ch01 | pass, 6 s | 42 passed, 0 failed | pass (42) | 9 questions | identical | 12 s |
| ch02 | pass, 6 s | 64 passed, 0 failed | pass (64) | 9 | identical | 16 s |
| ch03 | pass, 261 s | 90 passed, 0 failed | pass (90) | 9 | identical | 280 s |
| ch04 | pass, 123 s | 106 passed, 0 failed | pass (106) | 9 | identical | 146 s |
| ch05 | pass, 280 s | 112 passed, 0 failed | pass (112) | 9 | identical | 308 s |
| ch06 | pass, 333 s | 128 passed, 0 failed | pass (128) | 9 | identical | 364 s |
| ch07 | pass, 454 s | 137 passed, 0 failed | pass (137) | 9 | identical | 492 s |
| ch08 | pass, 149 s | 143 passed, 0 failed | pass (143) | 8 | identical | 188 s |
| ch09 | pass, 267 s | 165 passed, 0 failed | pass (165) | 9 | identical | 319 s |
| ch10 | pass, 54 s | 197 passed, 0 failed | pass (197) | 9 | identical | 117 s |

Totals over the ten tags: 1184 tests passed and 0 failed in `cargo test --release`, the same 1184 in quorate-check; no
test is ignored and none needs `QUORATE_SEED`. Every quiz key parsed with nothing on standard error; `check byhand`
without `--answers` printed no answer section at any tag. The refused runs (ch03 1, ch04 3, ch05 2, ch06 3, ch07 1,
ch10 2) were written and checked by run.sh and are identical to the book's. The chapters' commands add up to 2242 s
(37 min); with the lab, the overlay check below and the comparisons, about 50 minutes.

Exact outputs matched at every tag: `quorate --version`, test counts, every simulated trace and seed sweep for
`swaledale`, the hunts' seeds, the by-hand numbers, the refused runs, TLC's verdicts, counts and depth for the
election spec, its 9-state counterexample, the raft.tla simulation run, and the referees' verdicts. Maelstrom: every
verdict the same as the book's (the naive store caught under the partition nemesis in ch03 and ch07, every Raft store
valid in ch05, ch06, ch07 and ch09). etcd elected a new leader in every round of ch04 and promoted the learner in ch06.
What differed is measured and the files say so: Maelstrom's counts and latencies, etcd's leaders, IDs and times, the
real `quorate` processes' timing and the leader they elected after a kill, TLC's seed and progress lines. The world-lab
files in each tag's `results/raw` (`chNN-world-*.txt`, ch03 to ch07 and ch09) were not remade: world-run.sh was not run.

## The public export's overlay

The export puts main's quiz banks, `byhand/chNN.rs`, chapter run.sh and README, and `results/raw` onto each tag
(DECISIONS.md). Checked here in the clone for each tag, with main's banks (chapters and Part reviews up to that tag)
and main's `byhand/chNN.rs` laid on it, check and quorate rebuilt, 103 s for all ten:

- `check byhand chNN --answers` with main's file equals main's `results/raw/chNN-byhand.txt` at every tag (main's
  `byhand` files differ from the tags' for ch02, ch03, ch04, ch06, ch07 and ch08).
- Every one of main's banks parses with the tag's quiz engine: `quiz BANK --key` exits 0 with nothing on standard error
  (chapter banks 9 questions each, ch08 8; Part reviews 4 each).

## Findings

1. **ch03's tag run.sh needs a chance result, and passed this time.** It requires the naive store's three-node
   `lin-kv` run with no nemesis to be valid; on this run it was. DECISIONS.md records that run failing 3 times in 10 on
   the author's Mac. Main's overlaid run.sh records that run's verdicts (`LIN_KV_3_TRIES`) without checking them, so a
   reader of the export is not affected. Not rerun with main's run.sh, as the tag's passed.
2. **ch05**: main's run.sh adds three `lin-kv` runs with no nemesis (none may be invalid); the tag's has none and
   passed. Not run here.
3. **ch08-tlc-vote-twice.txt's header says "exact: the verdict, the state counts and depth".** The verdict, depth 9
   and the 9-state trace matched; the counts TLC printed when it found the violation did not (17910 generated, 5980
   distinct, 3392 on the queue here; 17372, 5830, 3319 in the book), because with two workers the point at which one
   of them finds the violation depends on scheduling. The chapter text quotes none of these counts, and says that the
   pair TLC reports can change between runs; only the header's word "exact" is too strong for this file. The tag is
   final; main's run.sh writes the same header (line 93).
4. Measured values that differ from the book's are listed per chapter; in every case the shape the text promises
   held (the verdict, the order of events where seeded, the agreement between shops at the end).

No chapter failed, so no fix from main's overlay was needed to pass.
