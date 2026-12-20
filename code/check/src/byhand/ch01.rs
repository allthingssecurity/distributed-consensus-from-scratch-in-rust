//! Chapter 1, "Two tills, one sack of flour": the morning of §1.2 worked
//! step by step with its own small event list (written apart from
//! quorate's simulator), the arithmetic of §1.5 to §1.7, and the answers.

/// What happens at one shop at one time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum What {
    Customer,
    /// message n: 1 the question, 2 the answer, 3 "sold 1"
    Message(u32),
    Timer,
}

struct Morning {
    /// (time in ms, order written, shop, what): a list kept sorted by hand
    list: Vec<(u64, u32, &'static str, What)>,
    written: u32,
    book: i64,
    /// the answer tom got (sacks left)
    answer: i64,
    tom_waiting: bool,
    handed: [u32; 2], // ruth, tom
    sent: u32,
    lines: Vec<String>,
}

const TRIP: u64 = 60; // every message takes 60 ms
const PATIENCE: u64 = 300; // tom's customer waits 300 ms

impl Morning {
    fn write(&mut self, at: u64, shop: &'static str, what: What) {
        self.written += 1;
        self.list.push((at, self.written, shop, what));
    }

    /// Ruth's book starts at 1; tom's customer at 0 ms, ruth's at `ruth_at`.
    fn run(ruth_at: u64) -> Morning {
        let mut m = Morning {
            list: Vec::new(),
            written: 0,
            book: 1,
            answer: 0,
            tom_waiting: false,
            handed: [0, 0],
            sent: 0,
            lines: Vec::new(),
        };
        m.write(0, "tom", What::Customer);
        m.write(ruth_at, "ruth", What::Customer);
        let mut step = 0;
        loop {
            // take the earliest; on a tie, the one written first
            m.list.sort();
            if m.list.is_empty() {
                break;
            }
            let (t, _, shop, what) = m.list.remove(0);
            step += 1;
            let said = m.handle(t, shop, what);
            m.lines
                .push(format!("step {step} at {t} ms, {shop}: {said}"));
        }
        m
    }

    fn send(&mut self, t: u64, to: &'static str) -> String {
        self.sent += 1;
        let n = self.sent;
        self.write(t + TRIP, to, What::Message(n));
        format!("message {n} to {to} arrives {t} + {TRIP} = {} ms", t + TRIP)
    }

    fn handle(&mut self, t: u64, shop: &str, what: What) -> String {
        match (shop, what) {
            ("tom", What::Customer) => {
                self.tom_waiting = true;
                let msg = self.send(t, "ruth");
                self.write(t + PATIENCE, "tom", What::Timer);
                format!(
                    "customer; {msg}; timer 1 fires {t} + {PATIENCE} = {} ms",
                    t + PATIENCE
                )
            }
            ("ruth", What::Customer) if self.book > 0 => {
                self.book -= 1;
                self.handed[0] += 1;
                format!(
                    "customer; book {} − 1 = {}",
                    signed(self.book + 1),
                    signed(self.book)
                )
            }
            ("ruth", What::Customer) => "customer; none left".to_string(),
            ("ruth", What::Message(n)) if n == 1 => {
                self.answer = self.book;
                let msg = self.send(t, "tom");
                format!(
                    "message {n}; the book says {}; {msg}",
                    signed(self.book)
                )
            }
            ("ruth", What::Message(k)) => {
                self.book -= 1;
                format!(
                    "message {k}; book {} − 1 = {}",
                    signed(self.book + 1),
                    signed(self.book)
                )
            }
            ("tom", What::Message(n)) if self.answer > 0 => {
                self.tom_waiting = false;
                self.handed[1] += 1;
                let msg = self.send(t, "ruth");
                format!("message {n} says {} left; sells; {msg}", self.answer)
            }
            ("tom", What::Message(n)) => {
                self.tom_waiting = false;
                format!("message {n} says 0 left; sorry, none left")
            }
            ("tom", What::Timer) if self.tom_waiting => {
                self.tom_waiting = false;
                "timer 1; no answer: sorry".to_string()
            }
            _ => "timer 1; nobody waiting".to_string(),
        }
    }
}

/// A whole number as the book prints it in a sum: −1 with a minus sign.
fn signed(v: i64) -> String {
    if v < 0 {
        format!("−{}", -v)
    } else {
        format!("{v}")
    }
}

/// "a times in 100" after each of `n` messages gets through `keep` in 100.
fn all_arrive(keep: u64, n: u32) -> String {
    // whole hundredths of a percent, so the steps stay exact
    let mut parts = vec![format!("{keep}")];
    let mut v = keep * 100; // in hundredths
    for _ in 1..n {
        v = v * keep / 100;
        parts.push(format!("{keep}"));
    }
    let whole = v / 100;
    let frac = v % 100;
    let shown = match frac {
        0 => format!("{whole}"),
        f if f % 10 == 0 => format!("{whole}.{}", f / 10),
        f => format!("{whole}.{f:02}"),
    };
    let under = match n {
        2 => "100",
        3 => "10,000",
        _ => "?",
    };
    format!("{} / {under} = {shown} times in 100", parts.join(" × "))
}

pub fn run(answers: bool) {
    println!(
        "§1.2 key card: every message takes {TRIP} ms; a customer at \
         tom's waits {PATIENCE} ms; the book starts at 1 sack"
    );
    println!(
        "§1.2 the list at the start: 0 ms tom customer; 90 ms ruth customer"
    );
    let m = Morning::run(90);
    for l in &m.lines {
        println!("§1.2 {l}");
    }
    println!(
        "§1.2 sacks sold: ruth {} + tom {} = {}; there was 1",
        m.handed[0],
        m.handed[1],
        m.handed[0] + m.handed[1]
    );
    println!("§1.2 messages sent: {}", m.sent);

    // §1.5: the saturday run's numbers, read from its trace
    let f = "results/raw/ch01-saturday.txt";
    println!(
        "§1.5 message 2 left alan at 100 ms and reached ruth at 336 ms: \
         336 − 100 = {} ms on the way ({f})",
        336 - 100
    );
    println!(
        "§1.5 message 4 left tom at 175 ms and reached ruth at 278 ms: \
         278 − 175 = {} ms; sent later, it arrived first ({f})",
        278 - 175
    );
    let (sacks, sold) = (2, 2);
    println!(
        "§1.5 the store: {sacks} sacks − {sold} sold = {} left; the book \
         says −1, one less, because message 10 arrived twice ({f})",
        sacks - sold
    );
    println!("§1.5 lose 20%: a question and its answer both arrive {}", {
        all_arrive(80, 2)
    });
    println!(
        "§1.5 lose 20%: question, answer and \"sold 1\" all arrive {}",
        { all_arrive(80, 3) }
    );

    // §1.6: how long tom's customer waits, and what a slow answer costs
    println!(
        "§1.6 answer in time: {TRIP} + {TRIP} = {} ms, inside {PATIENCE} ms",
        TRIP * 2
    );
    println!(
        "§1.6 slow answer: 400 + 400 = 800 ms, {} ms after the customer \
         left at {PATIENCE} ms",
        800 - PATIENCE
    );

    // §1.7: the cut-off run
    println!(
        "§1.7 cut off: ruth sold 1 + tom sold 1 + alan sold 0 = {} sacks; \
         there was 1 (results/raw/ch01-cut-off.txt)",
        1 + 1
    );

    if answers {
        println!("-- answers --");
        println!(
            "G1.1 yes: tom's customer gets a sack, and the book ends at {}",
            signed(m.book)
        );
        println!("G1.2 the same lines: one seed, one run");
        println!(
            "G1.3 the same 5 lines for tom in all three runs, up to 0.300 s"
        );
        println!(
            "G1.4 2 sacks: ruth's and tom's; alan turned his customer away"
        );
        let early = Morning::run(50);
        for l in &early.lines {
            println!("1.Y1 {l}");
        }
        println!(
            "1.Y1 sacks sold: ruth {} + tom {} = {}; book ends at {}",
            early.handed[0],
            early.handed[1],
            early.handed[0] + early.handed[1],
            signed(early.book)
        );
        println!(
            "1.Y2 no copies: book 2 − 1 − 1 = 0 left at the end \
             (results/raw/ch01-saturday-no-copies.txt)"
        );
        println!("1.Y3 lose 10%: all three arrive {}", all_arrive(90, 3));
        println!("ch01-1 the book ends at {} sacks", signed(m.book));
        println!("ch01-2 {} messages for one sale at tom's till", m.sent);
        println!("ch01-3 {}", all_arrive(80, 2));
        println!("ch01-8 the store: 2 − 2 = 0 sacks; the book: −1");
    }
}
