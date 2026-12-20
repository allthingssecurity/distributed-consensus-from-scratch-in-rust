//! Chapter 8, "Finding the bug before the customers do": the shop time a
//! sweep covers, the runs a shrink takes, the two refusals of the PreVote
//! gap, and how many states the election spec could have. Written apart
//! from quorate: every number is worked again from its rule.

/// The simulated length of one run, in seconds (hunt.rs: UNTIL).
const RUN_S: u64 = 10;

/// Raft's up-to-date rule ([P] §5.4.1): a ledger whose last line is
/// (index, term) is at least as up to date as (other_index, other_term).
fn up_to_date(last: (u64, u64), other: (u64, u64)) -> bool {
    last.1 > other.1 || (last.1 == other.1 && last.0 >= other.0)
}

/// The runs one shrink pass takes over `n` faults: one run each.
fn shrink_runs(passes: &[u64]) -> u64 {
    passes.iter().sum()
}

pub fn run(answers: bool) {
    // §8.2 what a sweep covers
    let seeds = 5000u64;
    let shop_s = seeds * RUN_S;
    println!(
        "§8.2 a sweep: {seeds} seeds × {RUN_S} s = {shop_s} s of shop time, about {:.1} hours",
        shop_s as f64 / 3600.0
    );

    // §8.3 shrinking seed 228: 11 faults, 4 dropped in the first pass
    let first = 11u64;
    let kept = first - 4;
    println!(
        "§8.3 shrinking seed 228: a pass over {first} faults drops 4, a pass over {kept} drops none: {first} + {kept} = {} runs",
        shrink_runs(&[first, kept])
    );

    // §8.3 the stall: alan (term 6, last line (2, term 5)), tom (term 7,
    // empty ledger); each asks for the term after its own
    let (alan_term, alan_last) = (6u64, (2u64, 5u64));
    let (tom_term, tom_last) = (7u64, (0u64, 0u64));
    let alan_asks = alan_term + 1;
    println!(
        "§8.3 alan asks for term {alan_asks}; tom is in term {tom_term}: {alan_asks} > {tom_term} is {}, so tom refuses",
        alan_asks > tom_term
    );
    let tom_asks = tom_term + 1;
    println!(
        "§8.3 tom asks for term {tom_asks} with last line {tom_last:?}; alan's is {alan_last:?}: up to date is {}, so alan refuses",
        up_to_date(tom_last, alan_last)
    );
    println!(
        "§8.3 the way out: if tom's refusal carried his term {tom_term}, alan would take it and ask for term {}; {} > {tom_term}, and alan's ledger is up to date: {}",
        tom_term + 1,
        tom_term + 1,
        up_to_date(alan_last, tom_last)
    );

    // §8.6 the election spec's size, terms and roles alone
    let (terms, roles, shops) = (3u64, 3u64, 3u32);
    println!(
        "§8.6 terms 0 to 2 and 3 roles: (3 × 3)^3 = {} ways for the shops' terms and roles",
        (terms * roles).pow(shops)
    );
    let requests = 2 * 3 * 2; // terms 1 and 2, 3 senders, 2 receivers each
    let votes = requests * 2; // each answered yes or no
    let kinds = requests + votes;
    println!(
        "§8.6 RequestVotes: 2 terms × 3 senders × 2 receivers = {requests}; Votes: {requests} × 2 answers (yes or no) = {votes}"
    );
    println!(
        "§8.6 messages: {requests} RequestVotes and {votes} Votes, {kinds} in all; sets of them: 2^{kinds} = {}",
        1u64 << kinds
    );

    if !answers {
        return;
    }
    println!("-- answers --");
    println!(
        "G8.1 seed 228 with chapter 7's PreVote: liveness broken at t=9.055 (results/raw/ch08-seed-228-gap.txt)"
    );
    // G8.2 the fixed run (results/raw/ch08-fixed-trace.txt): alan in
    // term 5 with last line (1, term 4), tom in term 8 with no lines
    let (alan_term, alan_last) = (5u64, (1u64, 4u64));
    let (tom_term, tom_last) = (8u64, (0u64, 0u64));
    let asks = alan_term + 1;
    println!(
        "G8.2 alan asks for term {asks}; tom is in term {tom_term}: {asks} > {tom_term} is {}, so tom refuses, and the refusal carries term {tom_term} (results/raw/ch08-fixed-trace.txt)",
        asks > tom_term
    );
    let again = tom_term + 1;
    println!(
        "G8.2 alan takes term {tom_term} from the refusal (term {alan_term} -> {tom_term}: follower), then asks for term {again}; {again} > {tom_term} is {}, and alan's ledger {alan_last:?} is up to date against tom's {tom_last:?}: {}, so tom grants his pre-vote for term {again}",
        again > tom_term,
        up_to_date(alan_last, tom_last)
    );
    println!(
        "G8.3 seed 3, 4 faults: a pass of 4 runs drops 3, a pass of 1 drops none: {} runs",
        shrink_runs(&[4, 1])
    );
    println!(
        "G8.4 TLC's trace for the planted bug: 9 states, ruth and tom both leaders in term 1"
    );
    let more = 20_000u64 * RUN_S;
    println!(
        "8.Y1 20000 seeds × {RUN_S} s = {more} s of shop time, about {:.1} days",
        more as f64 / 86_400.0
    );
    println!(
        "8.Y2 alan (term 1, last line (9, term 1)), tom (term 3, last line (3, term 1)): alan asks for term 2, 2 > 3 is {}; tom's ledger up to date: {}",
        2 > 3,
        up_to_date((3, 1), (9, 1))
    );
}
