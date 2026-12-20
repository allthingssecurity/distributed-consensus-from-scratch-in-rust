//! Chapter 7, "How many sacks are left?": how many orders a checker may
//! try, the messages a ReadIndex round costs, a lease's two edges, and
//! what a drifting clock does to them. Written apart from quorate: every
//! number is worked again from its rule.

/// n! : the orders of n operations that all overlap.
fn orders(n: u64) -> u64 {
    (1..=n).product()
}

/// 2^n : the sets of them a search can have placed.
fn sets(n: u32) -> u64 {
    1u64 << n
}

/// Half, rounded down, plus one.
fn majority(n: u64) -> u64 {
    n / 2 + 1
}

/// The true time a clock that runs at `rate` (1.0 keeps time) takes to
/// count `ms` of its own.
fn true_ms(ms: f64, rate: f64) -> f64 {
    ms / rate
}

/// One hour, in ms.
const HOUR: f64 = 3_600_000.0;

pub fn run(answers: bool) {
    // §7.2 the search
    for n in [3u64, 6, 10] {
        println!(
            "§7.2 {n} operations at once: {} orders, {} sets of them placed",
            orders(n),
            sets(n as u32)
        );
    }

    // §7.4 ReadIndex on three shops
    let m = majority(3);
    println!(
        "§7.4 three shops: a majority is {m}, the leader and {} other",
        m - 1
    );
    println!(
        "§7.4 one round: 2 heartbeats out and 2 replies back = {} messages, for any number of reads",
        2 + 2
    );
    println!(
        "§7.4 a ledger read: 1 line on each of 3 shops' disks = {} syncs, and 1 more line in every ledger",
        3
    );

    // §7.5 the lease's two edges (stale-read, lease run)
    let (lease, drift) = (1000u64, 10u64);
    let (wrote, came) = (1000u64, 1060u64);
    println!(
        "§7.5 tom's line 2 written at t=1.000: he answers alone until 1000 + {lease} - {drift} = {} ms",
        wrote + lease - drift
    );
    println!(
        "§7.5 alan got line 2 at t=1.060: he commits nothing before 1060 + {lease} + {drift} = {} ms",
        came + lease + drift
    );
    println!(
        "§7.5 the gap between them: {} ms = the message's 60 ms + 2 x {drift} ms",
        (came + lease + drift) - (wrote + lease - drift)
    );

    // §7.5 the drift a lease allows for
    let ruth = 50.0 * lease as f64 / HOUR;
    println!(
        "§7.5 ruth's till gains 50 ms an hour: over a {lease} ms lease, 50 x {lease} / 3,600,000 = {ruth:.4} ms"
    );
    let rate = drift as f64 / lease as f64;
    println!(
        "§7.5 a drift of {drift} ms in {lease} ms is {:.0}% of the time, {:.0} ms an hour",
        rate * 100.0,
        rate * HOUR
    );

    // §7.6 tom's slow till (lease-drift): from t=1.000 it runs at 0.4
    let left = (wrote + lease - drift - 1000) as f64;
    let t = 1000.0 + true_ms(left, 0.4);
    println!(
        "§7.6 tom's till runs at 0.4 from t=1.000: his {left:.0} ms of lease last {:.0} ms of true time, to t={:.3}",
        true_ms(left, 0.4),
        t / 1000.0
    );

    if !answers {
        return;
    }
    println!("-- answers --");
    println!(
        "G7.1 tom answers 5 at t=2.500: alan's 6 was written at t=1.820, but tom's copy never heard of it"
    );
    println!(
        "G7.2 six reads at once: up to {} orders without the cache, at most {} configurations with it",
        orders(6),
        sets(6)
    );
    println!(
        "G7.3 at the leader in london: ledger 100 ms, ReadIndex 100 ms (the nearest other shop, South Carolina, the lab's us-east, and back), lease 0 ms"
    );
    println!(
        "G7.4 tom's lease lasts to t={:.3} by true time; the checker finds his read at t=2.500",
        t / 1000.0
    );
    println!(
        "7.Y1 eight reads at once and nothing fits: up to {} orders tried without the cache, at most {} configurations with it",
        orders(8),
        sets(8)
    );
    let (lease, drift, wrote, came) = (2000u64, 20u64, 5000u64, 5090u64);
    println!(
        "7.Y2 lease {lease} ms, drift {drift} ms: the old leader answers alone until {wrote} + {lease} - {drift} = {} ms; the new one commits from {came} + {lease} + {drift} = {} ms",
        wrote + lease - drift,
        came + lease + drift
    );
}
