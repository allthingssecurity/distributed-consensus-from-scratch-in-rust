//! Chapter 5, "The ledger": how long a customer waits at the leader and
//! at a follower, the consistency check's comparison, the commit index
//! from the shops' match indexes, the Figure 8 count that does not move
//! it, and the wait a customer sees in each region with the leader in
//! London. Written apart from quorate: every number is worked again from
//! its rule.

/// Half, rounded down, plus one.
fn majority(n: usize) -> usize {
    n / 2 + 1
}

/// [P] Fig. 2, Leaders: the highest line a majority holds, from every
/// shop's match index (the leader's own last line included).
fn on_majority(held: &[u64]) -> u64 {
    let mut h = held.to_vec();
    h.sort_unstable_by(|a, b| b.cmp(a));
    h[majority(h.len()) - 1]
}

/// The commit rule: the majority's line, if it is of the leader's term.
fn commit(held: &[u64], terms: &[u64], term: u64, was: u64) -> u64 {
    let n = on_majority(held);
    if n > was && terms[n as usize - 1] == term {
        n
    } else {
        was
    }
}

fn list(v: &[u64]) -> String {
    let s: Vec<String> = v.iter().map(|x| x.to_string()).collect();
    s.join(", ")
}

/// [P] Fig. 2, AppendEntries rule 2: does the follower's ledger hold
/// line `prev` with term `prev_term`?
fn check(follower: &[u64], prev: u64, prev_term: u64) -> String {
    if prev == 0 {
        return "line 0 is before every ledger: accept".into();
    }
    match follower.get(prev as usize - 1) {
        None => format!("it has no line {prev}: refuse"),
        Some(t) if *t != prev_term => {
            format!("its line {prev} is from term {t}, not {prev_term}: refuse")
        }
        Some(t) => format!("its line {prev} is from term {t}: accept"),
    }
}

pub fn run(answers: bool) {
    let m = majority(3);
    // §5.2 a customer at the leader, and at a follower (append)
    let delay = 60;
    let at_leader = 2 * delay;
    let at_follower = delay + at_leader + delay;
    println!(
        "§5.2 at the leader: the line out to a follower and its answer back, {delay} + {delay} = {at_leader} ms"
    );
    println!(
        "§5.2 at a follower: passed to the leader {delay}, the leader's {at_leader}, the answer back {delay}: {at_follower} ms"
    );

    // §5.3 the consistency check (repair)
    let tom = [1, 1, 1, 1];
    println!(
        "§5.3 tom t1 t1 t1 t1, prev_log_index 3, prev_log_term 2: {}",
        check(&tom, 3, 2)
    );
    println!(
        "§5.3 tom t1 t1 t1 t1, prev_log_index 2, prev_log_term 1: {}",
        check(&tom, 2, 1)
    );

    // §5.4 the commit index from match indexes
    let held = [5, 4, 2];
    println!(
        "§5.4 ruth's last line and match indexes {}, high to low; the {m}nd of 3: line {} is on a majority",
        list(&held),
        on_majority(&held)
    );
    let five = [9, 7, 7, 5, 3];
    println!(
        "§5.4 five shops, {}: the {}rd highest: line {}",
        list(&five),
        majority(5),
        on_majority(&five)
    );

    // §5.5 Figure 8 (figure-8): ruth leads term 5 with t1 t2 t5
    let ruth = [1, 2, 5];
    let d = [3, 2, 0]; // ruth 3, tom 2, alan 0
    println!(
        "§5.5 ruth t1 t2 t5 in term 5, match indexes ruth {}, tom {}, alan {}: line {} is on a majority, from term {}, not 5: commit stays {}",
        d[0],
        d[1],
        d[2],
        on_majority(&d),
        ruth[on_majority(&d) as usize - 1],
        commit(&d, &ruth, 5, 0)
    );
    let e = [3, 3, 0];
    println!(
        "§5.5 tom holds line 3 too, ruth {}, tom {}, alan {}: line {} is on a majority, from term 5: commit {}",
        e[0],
        e[1],
        e[2],
        on_majority(&e),
        commit(&e, &ruth, 5, 0)
    );

    // §5.9 the wait in each region (code/lab/world-rtt.tsv)
    let (lu, um, lm) = (96.5, 312.0, 395.0);
    let commit_rtt = lu; // london's nearest other shop is us-east
    println!(
        "§5.9 the leader in London: a line commits when us-east answers, {lu} ms after it goes out"
    );
    println!(
        "§5.9 London's customer: 0 + {commit_rtt} = {:.1} ms",
        commit_rtt
    );
    println!(
        "§5.9 us-east's customer: {lu} (to London and back) + {commit_rtt} = {:.1} ms",
        lu + commit_rtt
    );
    println!(
        "§5.9 Mumbai's customer: {lm} (to London and back) + {commit_rtt} = {:.1} ms",
        lm + commit_rtt
    );
    println!(
        "§5.9 London cut off, the leader in us-east with Mumbai: {um} + {um} = {:.1} ms for Mumbai's customer",
        um + um
    );

    if answers {
        println!();
        println!("-- answers --");
        println!(
            "G5.1 {at_follower} ms: {delay} + {delay} + {delay} + {delay}"
        );
        println!(
            "G5.2 no: line 2 is from term 2, not 5; the commit index stays {}",
            commit(&d, &ruth, 5, 0)
        );
        println!("G5.3 {lm} + {commit_rtt} = {:.1} ms", lm + commit_rtt);
        let y1 = [12, 12, 10, 9, 4];
        let mut terms = vec![3u64; 12];
        terms[9] = 4; // line 10 from term 4, the leader's
        println!(
            "5.Y1 match indexes {}: line {} on a majority; from term 4, the leader's: commit {}",
            list(&y1),
            on_majority(&y1),
            commit(&y1, &terms, 4, 0)
        );
        let follower = [1, 1, 2, 2, 2];
        println!(
            "5.Y2 follower t1 t1 t2 t2 t2, prev_log_index 4, prev_log_term 3: {}",
            check(&follower, 4, 3)
        );
        println!(
            "5.Y2 then prev_log_index 3, prev_log_term 2: {}; lines 4 and 5 (t2 t2) are removed for t3 t3",
            check(&follower, 3, 2)
        );
        let (london, useast, mumbai) = (lu + lu, lu, um + lu);
        println!(
            "5.Y3 the leader in us-east: London {:.1}, us-east {:.1}, Mumbai {:.1} ms; mean {:.1} ms",
            london,
            useast,
            mumbai,
            (london + useast + mumbai) / 3.0
        );
        println!(
            "5.Y3 the leader in London: London {:.1}, us-east {:.1}, Mumbai {:.1} ms; mean {:.1} ms",
            lu,
            lu + lu,
            lm + lu,
            (lu + lu + lu + lm + lu) / 3.0
        );
    }
}
