//! Chapter 10's scenarios.
//!
//!   ledger     PBFT's normal case: Ruth is the primary of view 0, a
//!              customer at Alan's till gives a stock count
//!   gary-lies  view 3, Gary the primary: he tells Jess another count for
//!              his own request, sends Ruth a second pre-prepare, and
//!              changes his commit to Alan after tagging it; then a count
//!              at Ruth's till goes through him
//!   chain      chained HotStuff: a block a view, Gary silent in view 4
//!   dag        the DAG: four rounds of blocks, Bullshark's commit rule
//!
//! Every message takes 60 ms (the DAG's 20 to 80 ms), so the times can be
//! worked by hand.

use std::collections::{BTreeMap, BTreeSet};

use super::auth::Keys;
use super::dag::{self, Dag};
use super::hotstuff::{self, HotStuff};
use super::liar::{Liar, Lies, Shop};
use super::pbft::{Msg, Pbft, SHOPS, shops};
use crate::node::{Effect, Input, Millis, Node};
use crate::rng::Stream;
use crate::scenario::Rates;
use crate::sim::{Faults, Sim};

/// The shops' PBFT, in view `view`; Gary's wrapped with `lies` if any.
pub fn pbft_shops(
    seed: &str,
    faults: Faults,
    view: u64,
    lies: Option<Lies>,
) -> Sim<Shop> {
    let mut sim = Sim::new(seed, faults);
    for s in SHOPS {
        let keys = Keys::new(seed, s, &shops());
        let Ok(node) = Pbft::new(s, &shops(), 1, keys.clone(), view) else {
            continue;
        };
        let shop = match (&lies, s) {
            (Some(l), "gary") => Shop::Liar(Liar::new(
                node,
                keys,
                l.clone(),
                Stream::new(seed, "lies/gary"),
            )),
            _ => Shop::Correct(node),
        };
        sim.add(s, shop);
    }
    sim.hide_timers();
    sim.hide_messages(Msg::is_ask);
    sim
}

fn count(item: &str, n: i64) -> Msg {
    Msg::Customer {
        item: item.into(),
        count: n,
    }
}

/// The ledgers of the correct shops, line by line.
pub fn ledgers(sim: &Sim<Shop>) -> Vec<String> {
    let mut out = vec!["ledgers of the correct shops:".to_string()];
    let lines: BTreeSet<u64> = sim
        .nodes()
        .flat_map(|(_, s)| s.pbft().ledger().keys().copied())
        .collect();
    for (name, shop) in sim.nodes() {
        if shop.is_liar() {
            continue;
        }
        let l = shop.pbft().ledger();
        let row: Vec<String> = lines
            .iter()
            .map(|n| match l.get(n) {
                Some(r) => format!("{n}: {} = {}", r.item, r.count),
                None => format!("{n}: (blank)"),
            })
            .collect();
        out.push(format!("  {name:<8} {}", row.join("; ")));
    }
    out
}

/// How many messages each check refused, all shops together.
pub fn refusals(sim: &Sim<Shop>) -> Vec<String> {
    let mut all: BTreeMap<&str, u64> = BTreeMap::new();
    for (_, s) in sim.nodes() {
        for (why, n) in &s.pbft().refused {
            *all.entry(why).or_default() += n;
        }
    }
    if all.is_empty() {
        return vec!["refused: nothing".into()];
    }
    let parts: Vec<String> =
        all.iter().map(|(w, n)| format!("{w} {n}")).collect();
    vec![format!("refused: {}", parts.join(", "))]
}

const ONE_WAY: Millis = 60;

/// `quorate sim --scenario ledger`
pub fn ledger(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = pbft_shops(seed, rates.over(Faults::none(ONE_WAY)), 0, None);
    sim.customer(0, "alan", count("flour", 12));
    sim.run(1_000);
    let mut out = vec![sim.describe()];
    out.push("view 0: the primary is ruth".into());
    out.extend(sim.trace.iter().cloned());
    out.extend(ledgers(&sim));
    out.extend(refusals(&sim));
    out
}

/// `quorate sim --scenario gary-lies`
pub fn gary_lies(seed: &str, rates: &Rates) -> Vec<String> {
    let lies = Lies {
        until: 10_000,
        tell: BTreeMap::from([("jess".to_string(), 2)]),
        again: BTreeSet::from(["ruth".to_string()]),
        retouch: BTreeSet::from(["alan".to_string()]),
        ..Lies::default()
    };
    let mut sim =
        pbft_shops(seed, rates.over(Faults::none(ONE_WAY)), 3, Some(lies));
    sim.customer(0, "gary", count("flour", 12));
    sim.customer(1_000, "ruth", count("eggs", 30));
    sim.run(2_000);
    let mut out = vec![sim.describe()];
    out.push("view 3: the primary is gary, who lies".into());
    out.extend(sim.trace.iter().cloned());
    out.extend(ledgers(&sim));
    out.extend(refusals(&sim));
    out
}

/// `quorate sim --scenario chain`
pub fn chain(seed: &str, rates: &Rates) -> Vec<String> {
    let mut sim = Sim::new(seed, rates.over(Faults::none(ONE_WAY)));
    let counts = [
        ("ruth", "flour", 12),
        ("alan", "oats", 5),
        ("jess", "eggs", 30),
        ("gary", "flour", 40),
        ("ruth", "flour", 11),
        ("alan", "oats", 4),
        ("jess", "eggs", 29),
    ];
    for (shop, item, count) in counts {
        let msg = hotstuff::Msg::Customer {
            item: item.into(),
            count,
        };
        sim.customer(0, shop, msg);
    }
    // the counts are queued first, so each shop holds them as it starts
    for s in SHOPS {
        let keys = Keys::new(seed, s, &shops());
        let mut node = HotStuff::new(s, &shops(), keys, 500, 7);
        node.silent = s == "gary";
        sim.add(s, node);
    }
    sim.hide_timers();
    sim.hide_messages(hotstuff::Msg::is_vote);
    sim.run(3_000);
    let mut out = vec![sim.describe()];
    out.push(
        "leaders: view 1 ruth, 2 alan, 3 jess, 4 gary (silent), 5 ruth, \
         6 alan, 7 jess"
            .into(),
    );
    out.extend(sim.trace.iter().cloned());
    out.extend(sim.finish());
    out
}

/// A shop in the DAG scenario; Gary's (`lies`) sends Jess two different
/// blocks for round 1.
pub struct TwoFaced {
    pub node: Dag,
    keys: Keys,
    lies: bool,
}

impl Node for TwoFaced {
    type Msg = dag::Msg;

    fn handle(
        &mut self,
        now: Millis,
        input: Input<dag::Msg>,
    ) -> Vec<Effect<dag::Msg>> {
        let mut out = Vec::new();
        for e in self.node.handle(now, input) {
            let Effect::Send {
                to,
                msg: dag::Msg::Propose { block, tag },
            } = e
            else {
                out.push(e);
                continue;
            };
            if self.lies && block.round == 1 && to == "jess" {
                let mut other = block.clone();
                other.cmd = "flour = 44".into();
                let m = dag::Msg::Propose {
                    block: other,
                    tag: [0; 32],
                };
                let t = self.keys.tag(&to, &m.body()).unwrap_or([0; 32]);
                out.push(Effect::Note(format!(
                    "{} sends jess two blocks for round 1: {} and flour = 44",
                    self.keys.me(),
                    block.cmd
                )));
                out.push(Effect::Send {
                    to: to.clone(),
                    msg: m.with_tag(t),
                });
            }
            out.push(Effect::Send {
                to,
                msg: dag::Msg::Propose { block, tag },
            });
        }
        out
    }

    fn status(&self) -> String {
        self.node.status()
    }
}

/// `quorate sim --scenario dag`
pub fn dag(seed: &str, rates: &Rates) -> Vec<String> {
    let mut f = Faults::none(0);
    f.delay = (20, 80);
    let mut sim = Sim::new(seed, rates.over(f));
    for (shop, item, count) in [
        ("ruth", "flour", 12),
        ("alan", "oats", 5),
        ("jess", "eggs", 30),
        ("gary", "flour", 40),
    ] {
        let msg = dag::Msg::Customer {
            item: item.into(),
            count,
        };
        sim.customer(0, shop, msg);
    }
    for s in SHOPS {
        let keys = Keys::new(seed, s, &shops());
        let node = Dag::new(s, &shops(), keys.clone(), 5);
        let lies = s == "gary";
        sim.add(s, TwoFaced { node, keys, lies });
    }
    sim.hide_timers();
    sim.hide_messages(|m| !m.is_customer());
    sim.run(5_000);
    let mut out = vec![sim.describe()];
    out.push("anchors: round 2 ruth, round 4 alan".into());
    out.extend(sim.trace.iter().cloned());
    out.push("the order at each shop:".into());
    for (name, shop) in sim.nodes() {
        let o: Vec<String> =
            shop.node.order().iter().map(|b| b.name()).collect();
        out.push(format!("  {name:<8} {}", o.join(" ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(out: &[String], part: &str) -> bool {
        out.iter().any(|l| l.contains(part))
    }

    #[test]
    fn ledger_writes_line_1_at_every_shop() {
        let out = ledger("swaledale", &Rates::default());
        for s in ["ruth", "alan", "jess"] {
            assert!(has(&out, &format!("{s:<8} 1: flour = 12")), "{out:#?}");
        }
        assert!(has(&out, "refused: nothing"));
    }

    #[test]
    fn gary_lies_leaves_jess_blank_and_no_shop_wrong() {
        let out = gary_lies("swaledale", &Rates::default());
        assert!(
            has(&out, "ruth     1: flour = 12; 2: eggs = 30"),
            "{out:#?}"
        );
        assert!(has(&out, "alan     1: flour = 12; 2: eggs = 30"));
        assert!(has(&out, "jess     1: (blank); 2: eggs = 30"));
        assert!(has(&out, "its tag does not check"));
        assert!(has(&out, "second pre-prepare for view 3, slot 1"));
    }

    #[test]
    fn chain_commits_b5_with_b2_and_b3_after_the_silent_view() {
        let out = chain("swaledale", &Rates::default());
        assert!(has(&out, "gary keeps back its proposal for view 4"));
        assert!(has(&out, "commits b2, b3, b5: b5, b6 and b7"));
    }

    #[test]
    fn dag_orders_the_same_at_every_shop_for_many_seeds() {
        for seed in ["swaledale", "1", "2", "3", "4", "5"] {
            let out = dag(seed, &Rates::default());
            let at = out
                .iter()
                .position(|l| l == "the order at each shop:")
                .unwrap_or(0);
            let orders: BTreeSet<&str> =
                out[at + 1..].iter().map(|l| &l[11..]).collect();
            assert_eq!(orders.len(), 1, "seed {seed}: {orders:#?}");
            assert!(has(&out, "second block for round 1"), "seed {seed}");
        }
    }
}
