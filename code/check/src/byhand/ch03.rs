//! Chapter 3, "Copies without consensus": the grow-only counter's merge,
//! which groups of shops meet when R + W > N, how many shops a quorum
//! needs to survive f cut off, Sunday's two stamps and the sale
//! last-writer-wins drops, and the naive store's grid. Written apart from
//! quorate: every number is worked again from its rule.

const SHOPS: [&str; 3] = ["ruth", "tom", "alan"];

/// 10:41:00.000, in milliseconds after midnight.
const TEN_41: i64 = (10 * 3600 + 41 * 60) * 1000;

/// A time of day from milliseconds after midnight.
fn hms(ms: i64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// 12590 -> "12,590"
fn grouped(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn counter(c: [u64; 3]) -> String {
    format!("[ruth {}, tom {}, alan {}]", c[0], c[1], c[2])
}

/// Every group of `k` shops out of the three, as bit sets.
fn groups(k: u32) -> Vec<u32> {
    (0u32..8).filter(|g| g.count_ones() == k).collect()
}

fn names(g: u32) -> String {
    let mut out = Vec::new();
    for (i, shop) in SHOPS.iter().enumerate() {
        if g & (1 << i) != 0 {
            out.push(*shop);
        }
    }
    out.join(" and ")
}

/// How many (read group, write group) pairs share a shop, of how many.
fn meets(r: u32, w: u32) -> (usize, usize) {
    let (rs, ws) = (groups(r), groups(w));
    let shared = rs
        .iter()
        .flat_map(|a| ws.iter().map(move |b| a & b))
        .filter(|both| *both != 0)
        .count();
    (shared, rs.len() * ws.len())
}

pub fn run(answers: bool) {
    // §3.4 the grow-only counter
    let ruth = [3, 1, 0];
    let tom = [2, 4, 0];
    let merged = [0, 1, 2].map(|i| ruth[i].max(tom[i]));
    println!(
        "§3.4 merge {} with {}: the larger of each entry = {}",
        counter(ruth),
        counter(tom),
        counter(merged)
    );
    println!(
        "§3.4 sacks sold: {} + {} + {} = {}",
        merged[0],
        merged[1],
        merged[2],
        merged.iter().sum::<u64>()
    );
    let again = [0, 1, 2].map(|i| merged[i].max(tom[i]));
    println!(
        "§3.4 merge tom's copy in again: {} = {}, no change",
        counter(again),
        again.iter().sum::<u64>()
    );
    let added = [0, 1, 2].map(|i| ruth[i] + tom[i]);
    println!(
        "§3.4 adding the copies instead: {} = {}, three sacks counted twice",
        counter(added),
        added.iter().sum::<u64>()
    );
    println!(
        "§3.4 the counter run: ruth 1 + 2 = 3, tom 2 + 1 = 3, alan 1: {} = {}",
        counter([3, 3, 1]),
        3 + 3 + 1
    );

    // §3.5 quorums
    for (r, w) in [(1, 1), (2, 2), (1, 3)] {
        let (shared, all) = meets(r, w);
        let rule = if r + w > 3 {
            "more than"
        } else {
            "not more than"
        };
        println!(
            "§3.5 R={r} W={w}: R + W = {} is {rule} N = 3; {shared} of {all} pairs of groups share a shop",
            r + w
        );
    }
    let (r, w) = (1u32, 1u32);
    for a in groups(r) {
        for b in groups(w) {
            if a & b == 0 && names(a) == "alan" && names(b) == "ruth" {
                println!(
                    "§3.5 R=1 W=1: the sale written at {}, the count read at {}: no shop in common",
                    names(b),
                    names(a)
                );
            }
        }
    }
    for g in groups(2) {
        println!("§3.5 a group of 2: {}", names(g));
    }
    println!("§3.5 two groups of 2 out of 3 share at least 2 + 2 − 3 = 1 shop");
    for (f, word) in [(1, "shop"), (2, "shops")] {
        println!(
            "§3.5 f = {f} {word} cut off: n = 2f + 1 = 2 × {f} + 1 = {} shops, a quorum of f + 1 = {}",
            2 * f + 1,
            f + 1
        );
    }
    println!(
        "§3.5 ruth cut off from both: 1 shop of the 2 a sale needs; the customer hears sorry"
    );

    // §3.6 Sunday: last-writer-wins
    let ruth_till = TEN_41 + 50 * 168 + 100;
    let tom_till = TEN_41 - 25 * 168 + 110;
    println!(
        "§3.6 ruth's stamp: 10:41:00.000 + {} + 100 = {}",
        grouped(50 * 168),
        hms(ruth_till)
    );
    println!(
        "§3.6 tom's stamp: 10:41:00.000 − {} + 110 = {}",
        grouped(25 * 168),
        hms(tom_till)
    );
    println!(
        "§3.6 ruth's stamp is later by {} ms; tom sold 110 − 100 = 10 ms after ruth",
        grouped(ruth_till - tom_till)
    );
    println!(
        "§3.6 ruth writes 5 − 2 = 3; tom writes 5 − 1 = 4; last-writer-wins keeps 3"
    );
    println!(
        "§3.6 sacks on the shelf: 5 − 2 − 1 = 2; the count says 3: tom's sale is lost"
    );

    // §3.7 the naive store, ruth cut off from t=0.200
    let mut lines = Vec::new();
    let mut copy = [5i64, 5, 5];
    lines.push(("1 ruth writes 5", copy));
    copy[0] = 4; // ruth's cas succeeds; its copies are lost
    lines.push(("2 ruth: if 5, set 4: done", copy));
    let read = copy[1];
    lines.push(("3 tom reads", copy));
    if copy[1] == 5 {
        copy = [4, 4, 4]; // tom's cas succeeds; its copies reach alan; ruth already 4
    }
    lines.push(("4 tom: if 5, set 4: done", copy));
    for (step, c) in &lines {
        println!(
            "§3.7 after step {step}: ruth {}, tom {}, alan {}",
            c[0], c[1], c[2]
        );
    }
    println!("§3.7 tom reads {read}, after ruth's step 2 had finished with 4");
    println!(
        "§3.7 two sales from 5, both done: 5 − 1 − 1 = 3 on the shelf; every copy says {}",
        copy[0]
    );
    // the whole-network run: ruth says done at 300 ms and sends the copy,
    // which takes the scenario's 60 ms (results/raw/ch03-naive-store.txt)
    let (done, trip) = (300, 60);
    println!(
        "§3.7 whole network: ruth says done at {done} ms; her copy reaches tom at {done} + {trip} = {} ms; for {} − {done} = {trip} ms tom's copy still says 5 (results/raw/ch03-naive-store.txt)",
        done + trip,
        done + trip
    );

    if answers {
        println!("-- answers --");
        println!(
            "G3.1 the gossip run: every shop holds all 4 slips once tom's cut heals"
        );
        println!(
            "G3.2 merging is the larger of each entry, so a copy merged twice adds nothing: still 7"
        );
        println!(
            "G3.3 R=1 W=1: 1 + 1 = 2, not more than 3: the count at alan misses the sale: 5 left (results/raw/ch03-quorum.txt)"
        );
        println!(
            "G3.3 R=2 W=2: 2 + 2 = 4, more than 3: the count at alan meets the sale: 4 left (results/raw/ch03-quorum.txt)"
        );
        println!("G3.4 sunday: the count says 3, the shelf holds 2");
        println!(
            "3.Y1 R=2 W=2 on 5 shops: 2 + 2 = 4, not more than 5: a count can miss a sale"
        );
        println!("3.Y1 on 5 shops, R=3 W=3: 3 + 3 = 6 > 5");
        println!(
            "3.Y2 merge [ruth 2, tom 0, alan 5] with [ruth 4, tom 1, alan 3] = [ruth 4, tom 1, alan 5] = 10"
        );
        println!(
            "3.Y3 R=3 W=1: 3 + 1 = 4 > 3, so a count meets every finished sale"
        );
        println!(
            "3.Y3 with one shop cut off, 2 of the 3 answers a count needs: every count says sorry"
        );
    }
}
