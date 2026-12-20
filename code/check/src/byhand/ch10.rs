//! Chapter 10, "Gary fiddles the ledger": why shops that may lie need
//! 3f + 1 of them, the odds of guessing a tag, PBFT's message count and
//! timing on the ledger scenario, what a quorum of 2f shares, chained
//! HotStuff's commit times and its authenticator counts, and the DAG's
//! overlap of parents and votes. Written apart from quorate: every number
//! is worked again from its rule.

/// Two groups of `a` and `b` among `n` shops share at least this many.
fn overlap(a: u64, b: u64, n: u64) -> i64 {
    a as i64 + b as i64 - n as i64
}

/// One message, ms, in the ledger and chain scenarios (exact: the
/// scenarios set it).
const HOP: u64 = 60;
/// A HotStuff view with no proposal ends after this long, ms (exact).
const VIEW_TIMEOUT: u64 = 500;

fn secs(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

pub fn run(answers: bool) {
    // §10.1 why 3f + 1
    for (n, f) in [(4u64, 1u64), (3, 1)] {
        let q = n - f;
        let both = overlap(q, q, n);
        let who = if both > f as i64 {
            format!("at least {both} - {f} = {} correct", both - f as i64)
        } else {
            "which may be the liar".to_string()
        };
        println!(
            "§10.1 n = {n}, f = {f}: wait for n - f = {q}; two groups of {q} \
             share at least {q} + {q} - {n} = {both} {}, {who}",
            if both == 1 { "shop" } else { "shops" }
        );
    }
    let need: Vec<String> = (1..=3u64)
        .map(|f| format!("{} for f = {f}", 3 * f + 1))
        .collect();
    println!(
        "§10.1 n - f answers, two groups share n - 2f; more than f needs \
         n > 3f: n = 3f + 1 = {}",
        need.join(", ")
    );

    // §10.2 XOR, bit by bit, on one byte of a key
    let (k, ipad, opad) = (0x61u8, 0x36u8, 0x5cu8);
    println!(
        "§10.2 xor: 0x{k:02x} ^ 0x{ipad:02x} = {k:08b} ^ {ipad:08b} = {:08b} \
         = 0x{:02x}; 0x{k:02x} ^ 0x{opad:02x} = {k:08b} ^ {opad:08b} = \
         {:08b} = 0x{:02x}",
        k ^ ipad,
        k ^ ipad,
        k ^ opad,
        k ^ opad
    );

    // §10.2 a tag
    let odds = format!("{:.2e}", 2f64.powi(256)).replace('e', " × 10^");
    println!(
        "§10.2 a tag is 32 bytes = {} bits: a guess is right 1 time in \
         2^256 = {}",
        32 * 8,
        odds
    );

    // §10.3 PBFT's normal case on the ledger scenario
    let n = 4u64;
    let shops = ["ruth", "alan", "jess", "gary"];
    let views: Vec<String> = [0u64, 3, 4, 5]
        .iter()
        .map(|v| {
            format!(
                "view {v}: {v} mod 4 = {}, {}",
                v % n,
                shops[(v % n) as usize]
            )
        })
        .collect();
    println!(
        "§10.3 the primary of view v is shop v mod 4: {}",
        views.join("; ")
    );
    let (pre, prep, commit) = (n - 1, (n - 1) * (n - 1), n * (n - 1));
    println!(
        "§10.3 ledger, n = 4: request 1, pre-prepare n - 1 = {pre}, prepare \
         (n - 1) × (n - 1) = {prep}, commit n × (n - 1) = {commit}: {} \
         messages",
        1 + pre + prep + commit
    );
    println!(
        "§10.3 ledger: request, pre-prepare, prepare, commit at {HOP} ms \
         each: 4 × {HOP} = {} ms",
        4 * HOP
    );
    println!(
        "§10.3 prepared: the pre-prepare and 2f = 2 matching prepares; \
         written: 2f + 1 = 3 matching commits"
    );
    println!(
        "§10.3 gary-lies: jess holds flour = 14 and 2 commits for 12, not \
         2f + 1 = 3: her line 1 stays blank"
    );

    // §10.4 the planted bug
    println!(
        "§10.4 quorum 2f + 1 = 3: two quorums share at least 3 + 3 - 4 = {} \
         shops; quorum 2f = 2: at least 2 + 2 - 4 = {}",
        overlap(3, 3, 4),
        overlap(2, 2, 4)
    );

    // §10.5 chained HotStuff
    let view = 2 * HOP;
    let b1 = 3 * view;
    let b5 = b1 + VIEW_TIMEOUT + 3 * view;
    println!(
        "§10.5 chain: a view is proposal + votes = 2 × {HOP} = {view} ms; \
         b1 commits at 3 × {view} = {b1} ms (t={})",
        secs(b1)
    );
    println!(
        "§10.5 chain: view 4 ends on the timer at {b1} + {VIEW_TIMEOUT} = {} \
         ms; b5, b6, b7 take 3 × {view} ms: b2, b3, b5 commit at {b5} ms \
         (t={})",
        b1 + VIEW_TIMEOUT,
        secs(b5)
    );
    println!(
        "§10.5 quorate's chain, n = 4: a proposal to n - 1 = 3, votes n × \
         (n - 1) = 12: 15 messages a view"
    );
    for n in [4u64, 100] {
        println!(
            "§10.5 n = {n}, authenticators a view (orders of growth, \
             HotStuff's Table 1): PBFT n² = {}, n³ = {} after a leader \
             fails; HotStuff n = {n} either way",
            n * n,
            n * n * n
        );
    }

    // §10.6 the DAG
    println!(
        "§10.6 dag: a block names 2f + 1 = 3 parents; an anchor needs f + 1 \
         = 2 votes; 3 + 2 - 4 = {} block of the voting round is in both",
        overlap(3, 2, 4)
    );

    if !answers {
        return;
    }
    println!("-- answers --");
    println!(
        "G10.1 three shops: ruth's group {{ruth, gary}} and jess's {{jess, \
         gary}} share {} shop, gary",
        overlap(2, 2, 3)
    );
    println!(
        "G10.2 alan's customer hears at 4 × {HOP} = {} ms: request, \
         pre-prepare, prepare, commit",
        4 * HOP
    );
    println!(
        "G10.3 b7's certificate: b5, b6, b7 are views 5, 6, 7 in a row; b5 \
         commits, with b2 and b3 before it (b4 was never made)"
    );
    let f = 2u64;
    let n = 3 * f + 1;
    let q = 2 * f + 1;
    println!(
        "10.Y2 f = {f}: n = 3f + 1 = {n}, quorum 2f + 1 = {q}, two quorums \
         share {q} + {q} - {n} = {} = f + 1",
        overlap(q, q, n)
    );
}
