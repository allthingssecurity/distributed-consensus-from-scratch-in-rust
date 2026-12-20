//! Chapter 4, "Electing a book-keeper": a majority of three shops and why
//! two majorities always share a shop, the first election's times, the
//! up-to-date rule's three comparisons, the split vote's spread, how far a
//! cut-off shop's term climbs, CheckQuorum's count, and the election
//! timeout against the slowest round trip. Written apart from quorate:
//! every number is worked again from its rule.

/// Half, rounded down, plus one.
fn majority(n: u32) -> u32 {
    n / 2 + 1
}

/// [P] §5.4.1: is the candidate's last line (index, term) at least as up
/// to date as the voter's?
fn up_to_date(candidate: (u64, u64), voter: (u64, u64)) -> bool {
    candidate.1 > voter.1 || (candidate.1 == voter.1 && candidate.0 >= voter.0)
}

fn verdict(candidate: (u64, u64), voter: (u64, u64)) -> String {
    let (ci, ct) = candidate;
    let (vi, vt) = voter;
    let why = if ct != vt {
        let later = if ct > vt {
            "the candidate's"
        } else {
            "the voter's"
        };
        format!("terms differ, {ct} against {vt}: {later} is later")
    } else if ci != vi {
        let longer = if ci > vi {
            "the candidate's"
        } else {
            "the voter's"
        };
        format!("same term {ct}, {ci} lines against {vi}: {longer} is longer")
    } else {
        format!("same term {ct}, same {ci} lines: a tie")
    };
    let answer = if up_to_date(candidate, voter) {
        "vote"
    } else {
        "refuse"
    };
    format!(
        "candidate ({ci}, term {ct}), voter ({vi}, term {vt}): {why}: {answer}"
    )
}

pub fn run(answers: bool) {
    // §4.1 one book-keeper a term
    let m = majority(3);
    println!("§4.1 a majority of 3 shops: 3 / 2 = 1, rounded down, + 1 = {m}");
    println!(
        "§4.1 two majorities: {m} + {m} = {} shops named, more than 3: at least {} shop is in both",
        2 * m,
        2 * m - 3
    );

    // §4.2 the first election (timers from results/raw/ch04-election.txt)
    let (ruth, tom, alan) = (269, 161, 204);
    let delay = 60;
    let arrives = tom + delay;
    let back = arrives + delay;
    println!(
        "§4.2 timers ruth {ruth}, tom {tom}, alan {alan} ms (results/raw/ch04-election.txt): tom's runs out first"
    );
    println!(
        "§4.2 tom's request reaches ruth and alan at {tom} + {delay} = {arrives} ms"
    );
    println!(
        "§4.2 alan stood at {alan} ms, before {arrives} ms: he has voted for himself; ruth, at {arrives} < {ruth}, has not"
    );
    println!(
        "§4.2 ruth's vote reaches tom at {arrives} + {delay} = {back} ms: tom 1 + ruth 1 = 2 votes, a majority"
    );

    // §4.3 the up-to-date rule
    println!("§4.3 {}", verdict((1, 1), (3, 2)));
    println!("§4.3 {}", verdict((2, 2), (3, 2)));
    println!("§4.3 {}", verdict((1, 3), (3, 2)));
    println!("§4.3 {}", verdict((3, 2), (3, 2)));

    // §4.5 the split vote
    let (lo, hi) = (150, 160);
    println!(
        "§4.5 timeouts {lo}..{hi} ms: the three stand within {} ms of each other, and a request takes {delay} ms: each votes for itself first",
        hi - lo
    );
    println!("§4.5 each candidate then holds 1 vote of the {m} it needs");

    // §4.6 the cut-off shop's term (results/raw/ch04-rejoin.txt)
    let cut = 3000;
    let (short, long) = (150, 300);
    println!(
        "§4.6 cut off {cut} ms, a timeout every {short} to {long} ms: {cut} / {long} = {} to {cut} / {short} = {} new terms",
        cut / long,
        cut / short
    );
    println!(
        "§4.6 the trace (results/raw/ch04-rejoin.txt): term 2 to term 16 = {} new terms",
        16 - 2
    );

    // §4.7 CheckQuorum
    println!(
        "§4.7 a leader that heard from 1 of 3 shops: 1 < {m}: it steps down"
    );

    // §4.10 the timeout against the round trip (code/lab/world-rtt.tsv)
    let rtt = 395;
    let one_way_min = rtt / 2; // half, rounded down
    let one_way_max = one_way_min + one_way_min * 10 / 100; // plus up to 10%
    let slowest = 2 * one_way_max;
    println!(
        "§4.10 London to Mumbai and back: {rtt} ms, more than the paper's longest timeout, {long} ms"
    );
    println!(
        "§4.10 the simulator's one way, in whole ms rounded down: {rtt} / 2 = {}, so {one_way_min}; 10% of {one_way_min} = {}, so {}",
        rtt as f64 / 2.0,
        one_way_min as f64 / 10.0,
        one_way_min * 10 / 100
    );
    println!(
        "§4.10 the simulator's one way: {one_way_min} to {one_way_min} + {} = {one_way_max} ms; a request and its vote: at most 2 × {one_way_max} = {slowest} ms",
        one_way_min * 10 / 100
    );
    println!(
        "§4.10 etcd's shortest timeout, 1000 ms, against {slowest} ms: {:.1} times as long",
        1000.0 / slowest as f64
    );

    if answers {
        println!();
        println!("-- answers --");
        println!(
            "G4.1 alan stands at {alan} ms, before tom's request reaches him at {arrives} ms: he refuses tom"
        );
        println!("G4.2 timeouts {lo}..{hi} ms, messages {delay} ms: 0 leaders");
        println!(
            "G4.3 between {} and {} new terms; the run: {}",
            cut / long,
            cut / short,
            16 - 2
        );
        println!("G4.4 {rtt} ms is more than {long} ms: no leader");
        let five = majority(5);
        println!(
            "4.Y1 5 shops: 5 / 2 = 2, rounded down, + 1 = {five}; {} may close",
            5 - five
        );
        println!("4.Y2 {}", verdict((7, 2), (5, 3)));
        println!("4.Y2 {}", verdict((2, 4), (5, 3)));
        println!(
            "4.Y3 the slowest request and vote: {slowest} ms; a shortest timeout of more than {slowest} ms"
        );
    }
}
