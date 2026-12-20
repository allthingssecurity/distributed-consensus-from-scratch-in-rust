//! Chapter 6, "Floods, photocopies and a new shop": two majorities that
//! share a shop only if one shop remembers its vote, what one sync costs a
//! shop that writes before it replies, the lines a snapshot leaves, a
//! majority of three and of four shops, and the two changes made at once
//! whose majorities share no shop. Written apart from quorate: every number
//! is worked again from its rule.

/// Half, rounded down, plus one.
fn majority(n: usize) -> usize {
    n / 2 + 1
}

/// The shops a cluster of `n` can lose and still have a majority.
fn tolerates(n: usize) -> usize {
    n - majority(n)
}

/// The shops two groups share at least: what they hold together, less the
/// shops there are (never below 0).
fn shared(a: usize, b: usize, shops: usize) -> usize {
    (a + b).saturating_sub(shops)
}

/// The median sync_all on the author's Mac, µs a record
/// (results/raw/ch06-fsync.txt: the median of the 5 runs).
const SYNC_US: f64 = 3957.0;

pub fn run(answers: bool) {
    // §6.1 two votes in one term
    let m3 = majority(3);
    println!("§6.1 three shops: a majority is 3 / 2 + 1 = {m3}");
    println!(
        "§6.1 ruth with alan, tom with alan: {m3} + {m3} = {} votes from 3 shops, so {} shop voted twice",
        m3 + m3,
        shared(m3, m3, 3)
    );
    // §6.1 the cost of writing before replying
    let per_sec = 1_000_000.0 / SYNC_US;
    println!(
        "§6.2 one sync_all {SYNC_US:.0} µs, about {:.1} ms (results/raw/ch06-fsync.txt): one record at a time, at most 1,000,000 / {SYNC_US:.0} = {:.0} a second",
        SYNC_US / 1000.0,
        per_sec
    );

    // §6.4 the stock-take (stock-take): a snapshot every 10 lines
    let (every, last, behind) = (10u64, 64u64, 4u64);
    let snap = last / every * every;
    println!(
        "§6.4 a snapshot every {every} lines, the ledger at line {last}: the last snapshot is at line {snap}, lines {} to {last} kept",
        snap + 1
    );
    println!(
        "§6.4 alan holds lines to {behind}; his next line, {}, is at or before {snap}: the leader sends its snapshot, then lines {} to {last}",
        behind + 1,
        snap + 1
    );

    // §6.5 Jess joins
    let m4 = majority(4);
    println!("§6.5 four shops: a majority is 4 / 2 + 1 = {m4}");
    println!(
        "§6.5 a learner does not count: with jess a learner, a majority is still {m3} of 3"
    );
    println!(
        "§6.5 old majority {m3} of 3, new majority {m4} of 4: {m3} + {m4} = {}, more than 4 shops: they share at least {}",
        m3 + m4,
        shared(m3, m4, 4)
    );
    println!(
        "§6.5 shops that may stop: 3 shops {}, 4 shops {}, 5 shops {}",
        tolerates(3),
        tolerates(4),
        tolerates(5)
    );

    // §6.6 two changes at once (two-changes): from ruth tom alan jess,
    // one leader removes alan, another removes tom
    println!(
        "§6.6 shops ruth tom jess: a majority is {m3} (ruth, tom); shops ruth alan jess: a majority is {m3} (alan, jess)"
    );
    println!(
        "§6.6 {m3} + {m3} = {} votes from 4 shops: the two majorities may share {} shops",
        m3 + m3,
        shared(m3, m3, 4)
    );

    if answers {
        println!();
        println!("-- answers --");
        println!(
            "G6.1 2 leaders in term 1: ruth's {m3} votes and tom's {m3} both hold alan's"
        );
        // G6.2 and 6.Y3 give the sync as 4.0 ms, so their answers are
        // worked from 4.0 ms, not from the measured median
        let given_ms = 4.0;
        let given_per_sec = 1000.0 / given_ms;
        println!(
            "G6.2 one sync_all of {given_ms:.1} ms: 1000 / {given_ms:.1} = {given_per_sec:.0} records a second"
        );
        println!(
            "G6.3 {m4} of 4; two shops stopped leave 2, fewer than {m4}: no line commits"
        );
        println!(
            "G6.4 yes: {m3} + {m3} = {} votes, not more than 4 shops: the two majorities may share no shop, so each side can elect and commit",
            m3 + m3
        );
        let (m5, m6) = (majority(5), majority(6));
        println!(
            "6.Y1 five shops: majority {m5}, may stop {}; six shops: majority {m6}, may stop {}",
            tolerates(5),
            tolerates(6)
        );
        let (every, last, behind) = (25u64, 140u64, 30u64);
        let snap = last / every * every;
        println!(
            "6.Y2 every {every}, ledger at {last}: snapshot at line {snap}; a follower at line {behind} needs line {}, at or before {snap}: the snapshot, then {} line(s), {} to {last}",
            behind + 1,
            last - snap,
            snap + 1
        );
        let batch = 10.0;
        println!(
            "6.Y3 {batch:.0} lines a sync_all of {given_ms:.1} ms: {batch:.0} × {given_per_sec:.0} = {:.0} lines a second, against {given_per_sec:.0} one at a time",
            batch * given_per_sec
        );
    }
}
