//! Chapter 2, "Clocks that don't agree": the receipts' times, the drift
//! table, Lamport's and the vector clocks on the morning's events, the
//! hybrid clock's pairs and its bound, and the answers. Written apart from
//! quorate: the morning's events are listed here by hand, in true-time
//! order, and every clock is worked again from its rule.

/// 10:41:00.000, in milliseconds after midnight.
const TEN_41: i64 = (10 * 3600 + 41 * 60) * 1000;

/// A time of day from milliseconds after midnight.
fn hms(ms: i64) -> String {
    let ms = ms.rem_euclid(24 * 3_600_000);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// 12600 -> "12,600"
fn grouped(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("−{out}") } else { out }
}

/// What one event is.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// send message n
    Send(u32),
    /// message n arrives
    Recv(u32),
    /// a sack handed to a customer
    Sale,
}

/// The morning, by hand: (true time ms, shop, what), in the order the
/// events happen. Six messages: 1 tom→ruth "any flour left?", 2 ruth→tom
/// "1 left", 3 ruth→tom and 4 ruth→alan "sold 1" after ruth's sale, 5
/// tom→ruth and 6 tom→alan "sold 1" after tom's.
const MORNING: [(i64, &str, Kind); 14] = [
    (0, "tom", Kind::Send(1)),
    (60, "ruth", Kind::Recv(1)),
    (60, "ruth", Kind::Send(2)),
    (90, "ruth", Kind::Sale),
    (90, "ruth", Kind::Send(3)),
    (90, "ruth", Kind::Send(4)),
    (120, "tom", Kind::Recv(2)),
    (120, "tom", Kind::Sale),
    (120, "tom", Kind::Send(5)),
    (120, "tom", Kind::Send(6)),
    (150, "tom", Kind::Recv(3)),
    (150, "alan", Kind::Recv(4)),
    (180, "ruth", Kind::Recv(5)),
    (180, "alan", Kind::Recv(6)),
];

fn events() -> &'static [(i64, &'static str, Kind)] {
    &MORNING
}

const SHOPS: [&str; 3] = ["ruth", "tom", "alan"];

fn shop_index(shop: &str) -> usize {
    SHOPS.iter().position(|s| *s == shop).unwrap_or(0)
}

fn what(kind: Kind) -> String {
    match kind {
        Kind::Send(n) => format!("sends message {n}"),
        Kind::Recv(n) => format!("takes in message {n}"),
        Kind::Sale => "sells the sack".to_string(),
    }
}

/// Lamport stamps for every event, with the working.
fn lamport() -> Vec<(u64, String)> {
    let mut clock = [0u64; 3];
    let mut sent = [0u64; 7];
    let mut out = Vec::new();
    for &(_, shop, kind) in events() {
        let i = shop_index(shop);
        let line = match kind {
            Kind::Recv(n) => {
                let was = clock[i];
                let m = sent[n as usize];
                clock[i] = was.max(m) + 1;
                format!(
                    "{shop} {}: the larger of {was} and {m}, plus 1 = {}",
                    what(kind),
                    clock[i]
                )
            }
            _ => {
                clock[i] += 1;
                if let Kind::Send(n) = kind {
                    sent[n as usize] = clock[i];
                }
                format!(
                    "{shop} {}: {} + 1 = {}",
                    what(kind),
                    clock[i] - 1,
                    clock[i]
                )
            }
        };
        out.push((clock[i], line));
    }
    out
}

type Vector = [u64; 3];

fn show(v: &Vector) -> String {
    format!("[ruth {}, tom {}, alan {}]", v[0], v[1], v[2])
}

/// Vector stamps for every event.
fn vectors() -> Vec<(Vector, String)> {
    let mut clock = [[0u64; 3]; 3];
    let mut sent = [[0u64; 3]; 7];
    let mut out = Vec::new();
    for &(_, shop, kind) in events() {
        let i = shop_index(shop);
        let line = match kind {
            Kind::Recv(n) => {
                let m = sent[n as usize];
                let was = clock[i];
                for k in 0..3 {
                    clock[i][k] = clock[i][k].max(m[k]);
                }
                let merged = clock[i];
                clock[i][i] += 1;
                format!(
                    "{shop} {}: larger of {} and {} each = {}; {shop} + 1 = {}",
                    what(kind),
                    show(&was),
                    show(&m),
                    show(&merged),
                    show(&clock[i])
                )
            }
            _ => {
                clock[i][i] += 1;
                if let Kind::Send(n) = kind {
                    sent[n as usize] = clock[i];
                }
                format!(
                    "{shop} {}: {shop} + 1 = {}",
                    what(kind),
                    show(&clock[i])
                )
            }
        };
        out.push((clock[i], line));
    }
    out
}

/// "before", "after" or "neither", entry by entry, with the working.
fn compare(a: &Vector, b: &Vector) -> (String, &'static str) {
    let mut parts = Vec::new();
    let (mut less, mut more) = (false, false);
    for k in 0..3 {
        let sign = if a[k] < b[k] {
            less = true;
            "<"
        } else if a[k] > b[k] {
            more = true;
            ">"
        } else {
            "="
        };
        parts.push(format!("{} {} {sign} {}", SHOPS[k], a[k], b[k]));
    }
    let verdict = match (less, more) {
        (false, false) => "the same",
        (true, false) => "before",
        (false, true) => "after",
        (true, true) => "neither",
    };
    (parts.join(", "), verdict)
}

/// A till's reading: true time, plus 50 ms an hour (ruth) or minus 25 ms
/// an hour (tom) over the week since it was set, rounded towards zero.
fn till(shop: &str, t: i64) -> i64 {
    let week = 7 * 24 * 3_600_000;
    let gain = match shop {
        "ruth" => 50,
        "tom" => -25,
        _ => 0,
    };
    TEN_41 + t + (week + t) * gain / 3_600_000
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
struct Pair {
    l: i64,
    c: u64,
}

fn pair(p: Pair) -> String {
    format!("({}, {})", hms(p.l), p.c)
}

/// The hybrid clock's send rule, worked: (new pair, working).
fn hlc_send(old: Pair, pt: i64, fmt: fn(i64) -> String) -> (Pair, String) {
    let l = old.l.max(pt);
    let (c, why) = if l == old.l {
        (
            old.c + 1,
            format!("l stays {}, so c = {} + 1", fmt(l), old.c),
        )
    } else {
        (0, format!("the till is ahead, so l = {} and c = 0", fmt(l)))
    };
    (Pair { l, c }, why)
}

/// The receive rule, worked.
fn hlc_recv(
    old: Pair,
    m: Pair,
    pt: i64,
    fmt: fn(i64) -> String,
) -> (Pair, String) {
    let l = old.l.max(m.l).max(pt);
    let (c, why) = if l == old.l && l == m.l {
        let c = old.c.max(m.c) + 1;
        (
            c,
            format!(
                "l = {} from both, c = larger of {} and {}, plus 1",
                fmt(l),
                old.c,
                m.c
            ),
        )
    } else if l == old.l {
        (old.c + 1, format!("l stays {}, c = {} + 1", fmt(l), old.c))
    } else if l == m.l {
        (
            m.c + 1,
            format!("l = {} from the message, c = {} + 1", fmt(l), m.c),
        )
    } else {
        (0, format!("l = {} from the till, c = 0", fmt(l)))
    };
    (Pair { l, c }, why)
}

fn plain(n: i64) -> String {
    n.to_string()
}

pub fn run(answers: bool) {
    // §2.1 the receipts
    let ruth_sale = till("ruth", 90);
    let tom_sale = till("tom", 120);
    println!(
        "§2.1 ruth's till at t=0 reads {}; her receipt: + 90 ms = {}",
        hms(till("ruth", 0)),
        hms(ruth_sale)
    );
    println!(
        "§2.1 tom's till at t=0 reads {}; his receipt: + 120 ms = {}",
        hms(till("tom", 0)),
        hms(tom_sale)
    );
    println!(
        "§2.1 tom's receipt is earlier by {} − {} = {} ms",
        hms(ruth_sale),
        hms(tom_sale),
        grouped(ruth_sale - tom_sale)
    );
    println!(
        "§2.1 true time: ruth's sale at 90 ms, tom's at 120 ms; ruth's first by 120 − 90 = 30 ms"
    );

    // §2.2 drift and skew
    for (shop, gain, word) in [("ruth", 50, "gains"), ("tom", 25, "loses")] {
        for (hours, when) in [(1, "an hour"), (24, "a day"), (168, "a week")] {
            println!(
                "§2.2 {shop}'s till {word} {gain} ms an hour; after {when}: {gain} × {hours} = {} ms",
                grouped(gain * hours)
            );
        }
    }
    println!(
        "§2.2 apart after a week: {} + {} = {} ms",
        grouped(50 * 168),
        grouped(25 * 168),
        grouped(50 * 168 + 25 * 168)
    );
    println!(
        "§2.2 {} ms apart, less the 30 ms between the sales: {} − 30 = {} ms",
        grouped(12_600),
        grouped(12_600),
        grouped(12_600 - 30)
    );
    println!(
        "§2.2 set right every morning: a day later {} + {} = {} ms apart, more than 30 ms",
        grouped(50 * 24),
        grouped(25 * 24),
        grouped(50 * 24 + 25 * 24)
    );

    // §2.4 Lamport
    println!(
        "§2.4 alan's clock at 3 sends to tom's at 1: the larger of 1 and 3, plus 1 = {}",
        1.max(3) + 1
    );
    let lam = lamport();
    for (_, line) in &lam {
        println!("§2.4 {line}");
    }
    let stamp = |shop: &str, kind: Kind| {
        events()
            .iter()
            .position(|e| e.1 == shop && e.2 == kind)
            .map_or(0, |i| lam[i].0)
    };
    println!(
        "§2.4 tom's sale is stamped {}, ruth's message 4 {}: smaller, yet message 4 left at 90 ms and tom sold at 120 ms",
        stamp("tom", Kind::Sale),
        stamp("ruth", Kind::Send(4))
    );
    let mut sevens: Vec<(u64, &str, String)> = events()
        .iter()
        .zip(&lam)
        .filter(|(_, (s, _))| *s == 7)
        .map(|((_, shop, kind), (s, _))| (*s, *shop, what(*kind)))
        .collect();
    sevens.sort();
    let order: Vec<String> = sevens
        .iter()
        .map(|(s, shop, w)| format!("{shop} {w} ({s})"))
        .collect();
    println!(
        "§2.4 stamp 7, ties broken by name: {}",
        order.join(", then ")
    );

    // §2.5 vector clocks
    let vec = vectors();
    for (_, line) in &vec {
        println!("§2.5 {line}");
    }
    let vstamp = |shop: &str, kind: Kind| {
        events()
            .iter()
            .position(|e| e.1 == shop && e.2 == kind)
            .map_or([0; 3], |i| vec[i].0)
    };
    let rs = vstamp("ruth", Kind::Sale);
    let ts = vstamp("tom", Kind::Sale);
    let m2 = vstamp("ruth", Kind::Send(2));
    let (w, v) = compare(&rs, &ts);
    println!(
        "§2.5 ruth's sale {} against tom's sale {}: {w}: {v}",
        show(&rs),
        show(&ts)
    );
    let (w, v) = compare(&m2, &ts);
    println!(
        "§2.5 ruth's message 2 {} against tom's sale {}: {w}: {v}",
        show(&m2),
        show(&ts)
    );

    // §2.6 the hybrid clock, tiny numbers (till seconds)
    let zero = Pair { l: 0, c: 0 };
    let (r, why) = hlc_send(zero, 20, plain);
    println!(
        "§2.6 ruth sends, her till reads 20: {why}: ({}, {})",
        r.l, r.c
    );
    let tom0 = Pair { l: 7, c: 0 };
    let (t1, why) = hlc_recv(tom0, r, 8, plain);
    println!(
        "§2.6 tom (7, 0) takes it in, his till reads 8: larger of 7, 20, 8 is 20; {why}: ({}, {})",
        t1.l, t1.c
    );
    let (t2, why) = hlc_send(t1, 9, plain);
    println!(
        "§2.6 tom sells, his till reads 9: {why}: ({}, {})",
        t2.l, t2.c
    );
    let (t3, why) = hlc_send(t2, 21, plain);
    println!("§2.6 tom's till reads 21: {why}: ({}, {})", t3.l, t3.c);

    // §2.6 the hybrid clock on the set-back morning (ruth's till set right at 100 ms)
    let reading = |shop: &str, t: i64| {
        if shop == "ruth" && t >= 100 {
            TEN_41 + t
        } else {
            till(shop, t)
        }
    };
    let mut clocks = [zero; 3];
    let mut sent = [zero; 7];
    let mut sales = Vec::new();
    for &(t, shop, kind) in events() {
        let i = shop_index(shop);
        let pt = reading(shop, t);
        let (p, why) = match kind {
            Kind::Recv(n) => hlc_recv(clocks[i], sent[n as usize], pt, hms),
            _ => hlc_send(clocks[i], pt, hms),
        };
        clocks[i] = p;
        if let Kind::Send(n) = kind {
            sent[n as usize] = p;
        }
        if kind == Kind::Sale {
            sales.push((shop, p, pt));
        }
        println!(
            "§2.6 {shop} {}, till {}: {why}: {}",
            what(kind),
            hms(pt),
            pair(p)
        );
    }
    let (_, tp, tpt) = sales[1];
    println!(
        "§2.6 tom's sale: l − till = {} − {} = {} ms, within the {} ms the tills are apart",
        hms(tp.l),
        hms(tpt),
        grouped(tp.l - tpt),
        grouped(12_600)
    );
    let (_, rp, _) = sales[0];
    println!(
        "§2.6 tom's sale {} against ruth's sale {}: l {} < {}, so the pair puts tom's first",
        pair(tp),
        pair(rp),
        hms(tp.l),
        hms(rp.l)
    );

    if answers {
        println!("-- answers --");
        println!(
            "G2.1 tom's receipt shows the earlier time: {} against ruth's {}",
            hms(tom_sale),
            hms(ruth_sale)
        );
        println!(
            "G2.2 tom's sale is stamped {}, ruth's sale {}",
            stamp("tom", Kind::Sale),
            stamp("ruth", Kind::Sale)
        );
        println!("G2.3 {}", compare(&rs, &ts).1);
        println!(
            "G2.4 ruth's pair at 180 ms is {}, later than her sale's {}",
            pair(clocks[0]),
            pair(rp)
        );
        let m4 = vstamp("ruth", Kind::Send(4));
        let m6 = vstamp("tom", Kind::Send(6));
        let (w, v) = compare(&m4, &m6);
        println!(
            "2.Y1 message 4 {} against message 6 {}: {w}: {v}",
            show(&m4),
            show(&m6)
        );
        let alan_last = vec[13].0;
        let (w, v) = compare(&alan_last, &rs);
        println!(
            "2.Y1 alan's last {} against ruth's sale {}: {w}: {v}",
            show(&alan_last),
            show(&rs)
        );
        println!(
            "2.Y2 (results/raw/ch02-delayed.txt) ruth's sale [ruth 1, tom 0, alan 0] against tom's \"sorry\" [ruth 5, tom 3, alan 0]: {}",
            compare(&[1, 0, 0], &[5, 3, 0]).1
        );
        let (p, why) =
            hlc_recv(Pair { l: 20, c: 2 }, Pair { l: 20, c: 4 }, 9, plain);
        println!(
            "2.Y3 tom (20, 2) takes in (20, 4), his till reads 9: {why}: ({}, {})",
            p.l, p.c
        );
        println!(
            "ch02-1 tom's clock 1, message stamped 3: the larger, plus 1 = {}",
            1.max(3) + 1
        );
        println!(
            "ch02-2 50 ms an hour for a day: 50 × 24 = {} ms",
            grouped(50 * 24)
        );
        println!(
            "ch02-5 25 ms an hour for a week: 25 × 168 = {} ms",
            grouped(25 * 168)
        );
    }
}
