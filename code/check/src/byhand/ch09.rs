//! Chapter 9, "Market day": what a leader in London costs each place, the
//! quorum sizes of EPaxos* and of the Accord-style protocol, each shop's
//! fast-path wait at the world lab's round trips, the 60 ms traces of the
//! market scenarios, and the sums behind market-far's surprising rows.
//! Written apart from quorate: every number is worked again from its rule.

/// The world lab's round trips, ms (measured: results/raw/world-rtt.txt,
/// code/lab/world-rtt.tsv).
const RTT: [(&str, &str, f64); 10] = [
    ("london", "us-east", 96.5),
    ("london", "us-west", 155.0),
    ("london", "mumbai", 395.0),
    ("london", "sydney", 301.0),
    ("us-east", "us-west", 65.4),
    ("us-east", "mumbai", 312.0),
    ("us-east", "sydney", 201.0),
    ("us-west", "mumbai", 239.0),
    ("us-west", "sydney", 166.0),
    ("mumbai", "sydney", 150.0),
];

/// The shops and their places, in the book's order of places.
const SHOPS: [(&str, &str); 5] = [
    ("ruth", "london"),
    ("alan", "us-east"),
    ("jess", "us-west"),
    ("tom", "mumbai"),
    ("depot", "sydney"),
];

fn rtt(a: &str, b: &str) -> f64 {
    if a == b {
        return 0.0;
    }
    RTT.iter()
        .find(|(x, y, _)| (*x == a && *y == b) || (*x == b && *y == a))
        .map(|r| r.2)
        .expect("a pair in the table")
}

/// The round trips from `place` to the other four, smallest first.
fn others(place: &str) -> Vec<f64> {
    let mut v: Vec<f64> = SHOPS
        .iter()
        .filter(|(_, p)| *p != place)
        .map(|(_, p)| rtt(place, p))
        .collect();
    v.sort_by(|a, b| a.total_cmp(b));
    v
}

/// A leader at `at` with five shops: a majority is the leader and the two
/// nearest others, so it waits for the second nearest; a shop elsewhere
/// first sends the request to the leader and gets the answer back.
fn raft_wait(place: &str, at: &str) -> f64 {
    rtt(place, at) + others(at)[1]
}

fn ms(x: f64) -> String {
    let r = (x * 10.0).round() / 10.0;
    if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        format!("{r:.1}")
    }
}

/// EPaxos*'s f and e for n shops (the paper's §4: n ≥ 2e + f − 1).
fn epaxos_quorums(n: u64) -> (u64, u64, u64) {
    let f = (n - 1) / 2;
    let e = (f + 1).div_ceil(2);
    (f, e, n - e)
}

/// The Accord-style fast quorum, (n + f + 1) / 2 rounded up.
fn accord_fast(n: u64) -> u64 {
    let f = (n - 1) / 2;
    (n + f + 1).div_ceil(2)
}

pub fn run(answers: bool) {
    // §9.1 Raft with its leader in London
    for (shop, place) in SHOPS {
        let near = others("london")[1];
        let to = rtt(place, "london");
        println!(
            "§9.1 raft, leader in london: {shop} ({place}) {} + {} = {} ms",
            ms(to),
            ms(near),
            ms(raft_wait(place, "london"))
        );
    }

    // §9.2 EPaxos* quorums for five shops
    let (f, e, fast) = epaxos_quorums(5);
    println!(
        "§9.2 n = 5: f = (5 - 1) / 2 = {f}; e = ⌈(f + 1) / 2⌉ = ⌈3 / 2⌉ = {e}"
    );
    println!(
        "§9.2 fast quorum n - e = 5 - {e} = {fast}; slow quorum n - f = 5 - {f} = {}",
        5 - f
    );
    println!(
        "§9.2 the paper's bound n ≥ 2e + f - 1: 2 × {e} + {f} - 1 = {} ≤ 5",
        2 * e + f - 1
    );
    println!(
        "§9.2 the largest e: 2e + f - 1 ≤ n gives 2e ≤ 5 - {f} + 1 = {}, e ≤ {}; a larger e is a smaller fast quorum n - e",
        5 - f + 1,
        (5 - f + 1) / 2
    );
    println!(
        "§9.2 two groups of 3 among 5 shops share at least 3 + 3 - 5 = 1 shop"
    );
    for (shop, place) in SHOPS {
        let o = others(place);
        println!(
            "§9.2 epaxos* fast path at {shop} ({place}): the second nearest of {} = {} ms",
            o.iter().map(|x| ms(*x)).collect::<Vec<_>>().join(", "),
            ms(o[1])
        );
    }
    println!(
        "§9.2 market, 60 ms a message: PreAccept out, PreAcceptOK back: 60 + 60 = 120 ms"
    );

    // §9.3 and §9.4 the market scenario's two writes to key 0
    println!(
        "§9.3 tom's slow path: commit at 1.000 + 4 × 60 ms = 1.240 s; alan's at 1.010 + 4 × 60 ms = 1.250 s"
    );
    println!(
        "§9.4 tom executes when alan.1's commit arrives: 1.250 + 0.060 = 1.310 s, 310 ms after 1.000"
    );
    println!(
        "§9.4 alan executes when tom.1's commit arrives: 1.240 + 0.060 = 1.300 s, 290 ms after 1.010"
    );

    // §9.5 recovery
    println!(
        "§9.5 a fast path leaves the command unchanged at n - e = 5 - {e} = {fast} shops; {e} are outside them, and 3 answers hold at most {e} of those"
    );
    println!(
        "§9.5 recovery from |Q| = 3 answers: a fast path is possible if at least |Q| - e = 3 - {e} = {} pre-accepted it unchanged",
        3 - e
    );
    println!(
        "§9.5 recovery messages: Recover, RecoverOK, Validate, ValidateOK, Accept, AcceptOK, Commit: 3 round trips of 120 ms = 360 ms at 60 ms a message"
    );

    // §9.6 the Accord-style protocol
    let af = accord_fast(5);
    println!(
        "§9.6 accord fast quorum: (n + f + 1) / 2 = (5 + 2 + 1) / 2 = {af}; majority f + 1 = 3"
    );
    let (a2, m3) = (af as i64, 3_i64);
    println!(
        "§9.6 any two fast quorums and a majority share at least {a2} + {a2} + {m3} - 2 × 5 = {} shop; with quorums of 3: 3 + 3 + 3 - 2 × 5 = {}, none for sure",
        a2 + a2 + m3 - 10,
        3 + 3 + 3 - 10_i64
    );
    // alan's hybrid clock at 1.060 (chapter 2's receive rule): its l is
    // 1010 from alan.1; the till reads 1060, past both, so c starts at 0
    let l0 = 1010_u64;
    let l1 = l0.max(1000).max(1060);
    let c1 = 0_u64;
    let l2 = l1.max(1010).max(1060);
    let c2 = if l2 == l1 { c1 + 1 } else { 0 };
    println!(
        "§9.6 alan's clock, l = {l0}, takes in tom.1's (1000, 0) at 1060: l = max({l0}, 1000, 1060) = {l1}, c starts again at {c1}; then alan.1's (1010, 0): l stays {l2}, c = {c1} + 1 = {c2}: ({l2}, {c2}, alan)"
    );
    for (shop, place) in SHOPS {
        let o = others(place);
        println!(
            "§9.6 accord fast path at {shop} ({place}): the third nearest of {} = {} ms",
            o.iter().map(|x| ms(*x)).collect::<Vec<_>>().join(", "),
            ms(o[2])
        );
    }
    println!(
        "§9.6 market with a 70 ms reorder buffer: tom's PreAccept is taken at 1.000 + 0.070 = 1.070 s; the answers are back at 1.130 s: 130 ms"
    );
    println!(
        "§9.6 with the buffer, alan.1 leaves every buffer, alan's own too, at 1.010 + 0.070 = 1.080 s, after tom.1 at 1.070 s"
    );

    // §9.8 the sums behind market-far
    let tom_slow = 2.0 * others("mumbai")[1];
    println!(
        "§9.8 every write on key 0, writes 200 ms apart: ruth's leaves london 200 ms before tom's; london to mumbai one way is {} / 2 = {} ms",
        ms(rtt("london", "mumbai")),
        ms(rtt("london", "mumbai") / 2.0)
    );
    println!(
        "§9.8 epaxos* at tom, slow path: 2 × {} = {} ms",
        ms(others("mumbai")[1]),
        ms(tom_slow)
    );
    let to_alan = rtt("mumbai", "us-east") / 2.0;
    println!(
        "§9.8 mumbai to us-east one way: {} / 2 = {} ms",
        ms(rtt("mumbai", "us-east")),
        ms(to_alan)
    );
    println!(
        "§9.8 epaxos* at alan: tom's write commits {} ms after it starts, 200 ms before alan's; its commit takes {} ms to us-east: {} - 200 + {} = {} ms",
        ms(tom_slow),
        ms(to_alan),
        ms(tom_slow),
        ms(to_alan),
        ms(tom_slow - 200.0 + to_alan)
    );
    let ruth_fast = others("london")[2];
    let ruth_at_tom = ruth_fast + rtt("london", "mumbai") / 2.0 - 200.0;
    println!(
        "§9.8 accord at tom: its own fast path {} ms; ruth's earlier write commits {} ms after it starts and reaches mumbai {} ms later: {} + {} - 200 = {} ms; the larger is {} ms",
        ms(others("mumbai")[2]),
        ms(ruth_fast),
        ms(rtt("london", "mumbai") / 2.0),
        ms(ruth_fast),
        ms(rtt("london", "mumbai") / 2.0),
        ms(ruth_at_tom),
        ms(others("mumbai")[2].max(ruth_at_tom))
    );
    let tom_fast = others("mumbai")[2];
    println!(
        "§9.8 accord at alan: tom's write commits {} ms after it starts, 200 ms before alan's, and reaches us-east {} ms later: {} - 200 + {} = {} ms, above alan's own {} ms",
        ms(tom_fast),
        ms(to_alan),
        ms(tom_fast),
        ms(to_alan),
        ms(tom_fast - 200.0 + to_alan),
        ms(others("us-east")[2])
    );
    println!(
        "§9.8 raft at ruth: london's second nearest is us-west, {} ms",
        ms(others("london")[1])
    );

    if !answers {
        return;
    }
    println!("-- answers --");
    println!(
        "G9.1 tom in mumbai, leader in london: {} + {} = {} ms",
        ms(rtt("mumbai", "london")),
        ms(others("london")[1]),
        ms(raft_wait("mumbai", "london"))
    );
    println!(
        "G9.2 ruth's write, nothing else on key 1: PreAccept 60 + PreAcceptOK 60 = 120 ms, the fast path"
    );
    println!(
        "G9.3 one component {{alan.1, tom.1}}: counts equal, \"alan\" < \"tom\" is {}, so alan.1 then tom.1",
        "alan" < "tom"
    );
    for (shop, place) in SHOPS {
        println!(
            "9.Y1 raft, leader in us-east: {shop} ({place}) {} + {} = {} ms",
            ms(rtt(place, "us-east")),
            ms(others("us-east")[1]),
            ms(raft_wait(place, "us-east"))
        );
    }
    let (f7, e7, fast7) = epaxos_quorums(7);
    println!(
        "9.Y3 seven shops: f = {f7}, e = {e7}, epaxos* fast quorum {fast7}, accord fast quorum (7 + 3 + 1) / 2 rounded up = {}",
        accord_fast(7)
    );
}
