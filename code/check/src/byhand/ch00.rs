//! The scaffold's sample, the shape every chapter's file copies: the
//! numbers of the sample quiz bank (code/quiz/ch00-sample.txt), worked
//! with the four shops' small numbers.

/// A majority of n: more than half, so n / 2 rounded down, plus one.
fn majority(n: u32) -> u32 {
    n / 2 + 1
}

pub fn run(answers: bool) {
    // §0.1 a majority, and how many shops may be cut off while the rest
    // can still decide
    for n in [3, 5] {
        let m = majority(n);
        println!(
            "§0.1 majority of {n} = {n} / 2 rounded down + 1 = {m} shops; \
             {} may be cut off",
            n - m
        );
    }
    // §0.2 two groups of 2 out of 3 always share a shop: R + W > N
    let (n, r, w) = (3, 2, 2);
    println!(
        "§0.2 R + W = {r} + {w} = {} > N = {n}: they share at least \
         {} shop",
        r + w,
        r + w - n
    );
    // §0.3 outvoting liars: n = 3f + 1 shops, decisions need 2f + 1
    let f = 1;
    let shops = 3 * f + 1;
    let quorum = 2 * f + 1;
    println!("§0.3 f = {f}: n = 3 × {f} + 1 = {shops} shops");
    println!("§0.3 f = {f}: a decision needs 2 × {f} + 1 = {quorum} shops");
    if answers {
        println!("-- answers --");
        println!("ch00-1 {} shops: a majority of 5", majority(5));
        println!("ch00-4 {shops} shops: one liar outvoted");
    }
}
