# Distributed Consensus from Scratch in Rust — the code

This is the code for the book **[Distributed Consensus from Scratch in Rust: Clocks, Raft, Leaderless and Byzantine
Agreement, Tested by Simulation](https://leanpub.com/distributedconsensusfromscratchinrust)**. The book is set in Swaledale, in the Yorkshire Dales, where four community-owned
village shops share one stock ledger. Ruth keeps the ledger book, Tom's farm shop up the dale has a poor phone signal,
Alan wants every slip numbered, Jess opens a new shop halfway through, and in the last chapter Gary takes over a shop
and fiddles the entries.

The program the book builds is **quorate** ("having a quorum present"): a sans-I/O node that takes messages and clock
ticks in and gives messages and effects out, run three ways — in a seeded simulator on a pretend clock, under
Jepsen's Maelstrom on standard input and output, and over UDP between real machines. quorate uses only Rust's
standard library; it has no dependencies, not even for JSON. Its SHA-256 and HMAC (chapter 10) come from the
author's earlier TLS book, cut down to SHA-256 only, and are taught again.

The ten chapters, in four Parts:

1. **Two tills, one sack of flour:** why two machines disagree; the seeded simulator; FLP and CAP in plain words.
2. **Clocks that don't agree:** Lamport clocks, vector clocks and hybrid logical clocks, each worked by hand first.
3. **Copies without consensus:** gossip, a grow-only counter, quorums and last-writer-wins, checked by Maelstrom; a
   naive store that Maelstrom's linearizability checker fails; gossip across real regions.
4. **Electing a book-keeper:** Raft elections, PreVote and CheckQuorum; compared with etcd; elections across London,
   South Carolina and Mumbai.
5. **The ledger:** log replication, the commit rule and Figure 8; a key-value store that passes Maelstrom's
   linearizability check; commit waits measured per region.
6. **Floods, photocopies and a new shop:** what must be on disk, crash recovery, snapshots, and a fourth shop joining
   as a learner.
7. **How many sacks are left?:** a linearizability checker from scratch, ReadIndex, and lease reads sized from real
   clock drift.
8. **Finding the bug before the customers do:** deterministic simulation testing over thousands of seeds, which finds
   and fixes a PreVote stall the book itself shipped in chapters 4 to 7; TLA+ and TLC.
9. **Market day: agreement without a leader:** EPaxos\* and an Accord-style protocol, measured against Raft on five
   machines in five regions.
10. **Gary fiddles the ledger:** why one liar needs four shops (3f + 1), PBFT, HotStuff's chained commit rule, a small
    DAG-based protocol, and the 2026 frontier.

An appendix, "The world lab", shows how the five-region machines were made and how to use other providers or your own
machines.

## How the code is laid out

- `code/quorate`: the library and the `quorate` command (`quorate sim`, `raft`, `hunt`, `lincheck`, `quiz`, ...) and
  the Maelstrom node programs, with the tests.
- `code/check`: the second calculator, a Rust program in a workspace of its own that shares no code with quorate.
  `check byhand chNN` works each chapter's by-hand numbers out again.
- `code/chNN-*`: one folder per chapter, with a README listing the chapter's commands as numbered steps, `run.sh`,
  which repeats the chapter's runs on your Mac and checks the results, and, from chapter 3, `world-run.sh` for the
  real-machine runs.
- `code/quiz`: each chapter's questions for `quorate quiz chNN`, an offline quiz in your own terminal, with hints; no
  AI.
- `code/lab`: `fetch.sh` (a Java runtime, Maelstrom, the TLA+ tools and etcd, each checked against a pinned SHA-256
  and unpacked inside the clone), the gnuplot shim Maelstrom needs, `etcd-cluster.sh`, and the world lab
  (`world.sh`, `world-gcp.sh`, `world-hosts.example`, `world-rtt.tsv`).
- `code/tools/quorate-check.sh`: format, clippy, tests, std only, no `unsafe`, and the question banks.
- `results/raw/`: the outputs the book quotes, from the author's Mac and the world-lab sessions (machines named by
  region, no addresses).
- `results/verify/`: the final check of every chapter from a fresh clone on the Mac (`chNN-mac.txt`).

## Tags

Each chapter's code is a git tag, `ch01` to `ch10`. `git checkout chNN` gives quorate as that chapter leaves it; its
version is the chapter's (`quorate 0.1.0` at chapter 1, `quorate 0.10.0` at chapter 10). Corrections made after a
chapter was finished (quiz answers, the by-hand calculator, a chapter's `run.sh` and README, the world-lab scripts)
are included at every tag they apply to.

## Getting started

You need a terminal, git, a C linker and Rust. On macOS, install the Command Line Tools (`xcode-select --install`),
which also bring git. Install Rust through rustup (https://rustup.rs). `code/rust-toolchain.toml` names Rust 1.100.1,
and rustup fetches it the first time you run `cargo` in `code/`. Then open a new terminal and run:

```
git clone https://github.com/allthingssecurity/distributed-consensus-from-scratch-in-rust consensus-book
cd consensus-book
git checkout ch01
cd code
cargo run -q --release -- --version
```

It prints `quorate 0.1.0`. Chapters 1 and 2 need nothing more. From chapter 3, fetch the lab once, from the top of
the clone:

```
sh code/lab/fetch.sh
```

About 150 MB comes down the network (a Temurin 25 Java runtime, Maelstrom 0.2.4, the TLA+ tools 1.8.0 and etcd
3.7.5), all unpacked inside the clone; nothing is installed on your system. After each `git checkout chNN`, build
again as "Before you start" shows. The quiz, from `code/`: `cargo run -q --release -- quiz ch01`.

Everything in the chapters runs on your own machine, on `127.0.0.1` (ports 4701 to 4800). The real-machine runs are
optional: the appendix "The world lab" shows how they were made, what they cost
(about a cent for a session of a few minutes on Google Cloud, December 2026 prices), and how to run them on another
provider or on Linux machines of your own.

## What it was run on

- **The Mac:** an Apple M4 Pro with macOS 27.2.1, Rust 1.100.1, Maelstrom 0.2.4 on the Temurin 25.0.5.1 Java
  runtime, TLC 1.8.0 (tla2tools.jar) and etcd 3.7.5. Every chapter was written and run there, and each chapter's
  `run.sh`, tests, quiz and by-hand checks were run again at its tag from a fresh clone: all ten passed, 1,184 tests
  (`results/verify/`).
- **Real machines:** from chapter 3, quorate also ran over UDP on Google Cloud e2-micro machines with Debian 12, in up
  to five regions (London, South Carolina, Oregon, Mumbai, Sydney), one short session per chapter; the outputs are in
  `results/raw/chNN-world-*.txt`. A final check ran the lab on an arm64 machine and from a hand-written hosts file,
  as the appendix tells readers with their own machines to do (`results/raw/world-check-*.txt`).
- **A Linux desktop:** the chapters' local runs were not run on one for this edition. quorate uses only Rust's
  standard library, and Maelstrom, TLC and etcd publish Linux builds, so a Linux machine is expected to behave the
  same.
- **Known issue at an old tag:** at `ch03`, `run.sh` asks for the naive store's fault-free Maelstrom run to be valid,
  which fails by chance about 3 times in 10. This repository's `run.sh` for chapter 3 records that verdict without
  checking it, as the book's text explains.

## Learning code only

quorate is learning code. It follows the rules the book teaches and is checked against Maelstrom, TLC and etcd, but
it is not audited and not hardened. Do not use it to keep real data, and do not expose its ports to the internet.
The HMAC keys in this repository are throwaway values for simulated and local runs.

## Third-party code and licences

quorate's own code is MIT (see `LICENSE`). quorate and `check` have no dependencies. `code/quorate/src/vendor/`
holds SHA-256 and HMAC from the same author's earlier MIT-licensed TLS book, cut down to SHA-256 only;
each file says where it came from.

The lab downloads, each under its own terms and none of them in this repository: Eclipse Temurin (GPLv2 with the
Classpath Exception), Maelstrom (EPL-1.0), the TLA+ tools (MIT), etcd (Apache-2.0), and, in chapter 8, Diego
Ongaro's raft.tla (CC BY 4.0), fetched at a pinned commit.

## Trademarks

Rust is a trademark of the Rust Foundation. Apple, Mac and macOS are trademarks of Apple Inc., registered in the
United States and other countries. Google Cloud is a trademark of Google LLC. Linux is the registered trademark of
Linus Torvalds in the United States and other countries. Java is a trademark of Oracle and/or its affiliates. GitHub
is a trademark of GitHub, Inc. Other product names are trademarks of their owners. This book and quorate are not
affiliated with, sponsored by or endorsed by any company, foundation or project named here.

The shops and every person in the story are invented.

## License

MIT; see `LICENSE`.
