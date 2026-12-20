//! Chapter 3: one stock count, a copy at every shop, read and written
//! through quorums and merged by last-writer-wins.
//!
//! A sale at a shop works out the new count from the shop's own copy,
//! stamps it with the shop's hybrid logical clock (chapter 2) and sends it
//! to every other shop; the customer hears "sold" once W shops, this one
//! included, hold the new count. A count asks every other shop for its
//! copy and answers once R shops, this one included, have answered, with
//! the copy that has the newest stamp. A shop that is sent a count keeps
//! it only if its stamp is newer than the one it holds (last-writer-wins):
//! the older count is dropped, even when it was a sale.
//!
//! R + W > N (Dynamo: DeCandia et al., 2007, §4.5) makes every group of R
//! shops share at least one shop with every group of W shops, so a count
//! taken after a sale finished meets that sale. It does nothing for two
//! sales at once: last-writer-wins keeps one and drops the other.

use std::fmt;

use crate::clock::{Hlc, HlcStamp};
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// A count's stamp: the writing shop's hybrid clock, then the shop's name
/// to break a tie, so two stamps are never equal.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    pub hlc: HlcStamp,
    pub shop: NodeId,
}

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.shop.is_empty() {
            write!(f, "[the opening count]")
        } else {
            write!(f, "[hlc {} {}]", self.hlc, self.shop)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// a customer buys this many sacks
    Sell(i64),
    /// a customer asks how many sacks are left
    Count,
    /// to the customer: sold, and the count this shop wrote
    Sold {
        left: i64,
    },
    /// to the customer: the count
    Left(i64),
    Sorry(String),
    /// shop to shop: keep this count if its stamp is newer
    Store {
        op: u64,
        count: i64,
        stamp: Stamp,
    },
    Stored {
        op: u64,
    },
    /// shop to shop: send me your copy
    Fetch {
        op: u64,
    },
    Fetched {
        op: u64,
        count: i64,
        stamp: Stamp,
    },
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Sell(1) => write!(f, "1 sack, please"),
            Msg::Sell(n) => write!(f, "{n} sacks, please"),
            Msg::Count => write!(f, "how many sacks are left?"),
            Msg::Sold { left } => write!(f, "sold; the count is now {left}"),
            Msg::Left(n) => write!(f, "{n} left"),
            Msg::Sorry(why) => write!(f, "sorry, {why}"),
            Msg::Store { count, stamp, .. } => {
                write!(f, "store count {count} {stamp}")
            }
            Msg::Stored { .. } => write!(f, "stored"),
            Msg::Fetch { .. } => write!(f, "your count?"),
            Msg::Fetched { count, stamp, .. } => {
                write!(f, "count {count} {stamp}")
            }
        }
    }
}

/// The one request a shop is working on: a sale waiting for W answers,
/// or a count waiting for R.
struct Pending {
    customer: NodeId,
    op: u64,
    /// shops that have answered, this one included
    answers: usize,
    /// how many answers finish it: W for a sale, R for a count
    want: usize,
    /// a sale: the sacks sold and the count it wrote; a count: None
    sale: Option<(i64, i64)>,
    /// a count: the newest copy seen so far
    best: (Stamp, i64),
}

/// One shop's copy of the stock count.
pub struct Register {
    me: NodeId,
    others: Vec<NodeId>,
    r: usize,
    w: usize,
    /// how long a customer waits for the answers (ms)
    patience: Millis,
    count: i64,
    stamp: Stamp,
    hlc: Hlc,
    op: u64,
    pending: Option<Pending>,
    sold: i64,
}

impl Register {
    /// `me` among `shops`, every copy starting at `count`; a count needs
    /// `r` answers and a sale `w`.
    pub fn new(
        me: &str,
        shops: &[&str],
        count: i64,
        (r, w): (usize, usize),
        patience: Millis,
    ) -> Register {
        Register {
            me: me.to_string(),
            others: shops
                .iter()
                .filter(|s| **s != me)
                .map(|s| s.to_string())
                .collect(),
            r,
            w,
            patience,
            count,
            stamp: Stamp::default(),
            hlc: Hlc::default(),
            op: 0,
            pending: None,
            sold: 0,
        }
    }

    pub fn count(&self) -> i64 {
        self.count
    }

    /// Sacks this shop's customers were told they bought.
    pub fn sold(&self) -> i64 {
        self.sold
    }

    /// Last-writer-wins: keep `count` only if its stamp is newer.
    fn keep(&mut self, count: i64, stamp: Stamp) -> String {
        if stamp > self.stamp {
            let note = format!("keeps count {count} {stamp}");
            (self.count, self.stamp) = (count, stamp);
            note
        } else {
            format!("drops count {count} {stamp}: holds a newer one")
        }
    }

    /// Send `msg` to every other shop, and wait at most `patience`.
    fn ask_all(&self, msg: Msg) -> Vec<Effect<Msg>> {
        let mut out: Vec<Effect<Msg>> = self
            .others
            .iter()
            .map(|to| Effect::Send {
                to: to.clone(),
                msg: msg.clone(),
            })
            .collect();
        out.push(Effect::SetTimer {
            id: self.op,
            after: self.patience,
        });
        out
    }

    fn sell(&mut self, now: Millis, who: NodeId, n: i64) -> Vec<Effect<Msg>> {
        if n > self.count {
            let why = format!("only {} left", self.count);
            return vec![reply(who, Msg::Sorry(why))];
        }
        let left = self.count - n;
        let stamp = Stamp {
            hlc: self.hlc.tick(now),
            shop: self.me.clone(),
        };
        let note = self.keep(left, stamp.clone());
        self.op += 1;
        self.pending = Some(Pending {
            customer: who,
            op: self.op,
            answers: 1,
            want: self.w,
            sale: Some((n, left)),
            best: (stamp.clone(), left),
        });
        let mut out = vec![Effect::Note(note)];
        out.extend(self.ask_all(Msg::Store {
            op: self.op,
            count: left,
            stamp,
        }));
        out.extend(self.answered());
        out
    }

    fn ask_count(&mut self, who: NodeId) -> Vec<Effect<Msg>> {
        self.op += 1;
        self.pending = Some(Pending {
            customer: who,
            op: self.op,
            answers: 1,
            want: self.r,
            sale: None,
            best: (self.stamp.clone(), self.count),
        });
        let mut out = Vec::new();
        if self.r > 1 {
            out = self.ask_all(Msg::Fetch { op: self.op });
        }
        out.extend(self.answered());
        out
    }

    /// If enough shops have answered, answer the customer.
    fn answered(&mut self) -> Vec<Effect<Msg>> {
        let done = self.pending.as_ref().is_some_and(|p| p.answers >= p.want);
        if !done {
            return vec![];
        }
        let Some(p) = self.pending.take() else {
            return vec![];
        };
        let msg = match p.sale {
            Some((n, left)) => {
                self.sold += n;
                Msg::Sold { left }
            }
            None => Msg::Left(p.best.1),
        };
        vec![reply(p.customer, msg)]
    }
}

fn reply(to: NodeId, msg: Msg) -> Effect<Msg> {
    Effect::Send { to, msg }
}

impl Node for Register {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let (from, msg) = match input {
            Input::Start => return vec![],
            Input::Timer(id) => {
                // the customer's wait is over: too few shops answered
                let Some(p) = self.pending.take_if(|p| p.op == id) else {
                    return vec![];
                };
                let why = format!("{} of {} shops answered", p.answers, p.want);
                return vec![reply(p.customer, Msg::Sorry(why))];
            }
            Input::Message { from, msg } => (from, msg),
        };
        match msg {
            Msg::Sell(_) | Msg::Count if self.pending.is_some() => {
                let why = "one customer at a time".to_string();
                vec![reply(from, Msg::Sorry(why))]
            }
            Msg::Sell(n) => self.sell(now, from, n),
            Msg::Count => self.ask_count(from),
            Msg::Store { op, count, stamp } => {
                self.hlc.receive(now, stamp.hlc);
                let note = self.keep(count, stamp);
                vec![Effect::Note(note), reply(from, Msg::Stored { op })]
            }
            Msg::Fetch { op } => {
                let (count, stamp) = (self.count, self.stamp.clone());
                vec![reply(from, Msg::Fetched { op, count, stamp })]
            }
            Msg::Stored { op } => match &mut self.pending {
                Some(p) if p.op == op => {
                    p.answers += 1;
                    self.answered()
                }
                _ => vec![],
            },
            Msg::Fetched { op, count, stamp } => match &mut self.pending {
                Some(p) if p.op == op => {
                    p.answers += 1;
                    if stamp > p.best.0 {
                        p.best = (stamp, count);
                    }
                    self.answered()
                }
                _ => vec![],
            },
            _ => vec![],
        }
    }

    fn status(&self) -> String {
        format!("count {} {}; sold {}", self.count, self.stamp, self.sold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOPS: [&str; 3] = ["ruth", "tom", "alan"];

    fn msg(from: &str, msg: Msg) -> Input<Msg> {
        Input::Message {
            from: from.into(),
            msg,
        }
    }

    fn sent(out: &[Effect<Msg>]) -> Vec<(String, Msg)> {
        out.iter()
            .filter_map(|e| match e {
                Effect::Send { to, msg } => Some((to.clone(), msg.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_sale_waits_for_w_shops() {
        let mut ruth = Register::new("ruth", &SHOPS, 5, (2, 2), 300);
        let out = ruth.handle(10, msg("customer", Msg::Sell(1)));
        // a store to tom and to alan, and no answer to the customer yet
        assert_eq!(sent(&out).len(), 2);
        assert_eq!(ruth.count(), 4);
        let out = ruth.handle(70, msg("tom", Msg::Stored { op: 1 }));
        assert_eq!(
            sent(&out),
            vec![("customer".into(), Msg::Sold { left: 4 })]
        );
        // alan's late answer changes nothing
        assert!(
            ruth.handle(80, msg("alan", Msg::Stored { op: 1 }))
                .is_empty()
        );
        assert_eq!(ruth.sold(), 1);
    }

    #[test]
    fn a_count_takes_the_newest_of_r_copies() {
        let mut alan = Register::new("alan", &SHOPS, 5, (2, 2), 300);
        alan.handle(0, msg("customer", Msg::Count));
        let newer = Stamp {
            hlc: HlcStamp { l: 50, c: 0 },
            shop: "ruth".into(),
        };
        let fetched = Msg::Fetched {
            op: 1,
            count: 4,
            stamp: newer,
        };
        let out = alan.handle(60, msg("tom", fetched));
        assert_eq!(sent(&out), vec![("customer".into(), Msg::Left(4))]);
    }

    #[test]
    fn last_writer_wins_drops_the_older_sale() {
        let mut alan = Register::new("alan", &SHOPS, 5, (2, 2), 300);
        let stamp = |l, shop: &str| Stamp {
            hlc: HlcStamp { l, c: 0 },
            shop: shop.into(),
        };
        let store = |count, s| Msg::Store {
            op: 1,
            count,
            stamp: s,
        };
        alan.handle(160, msg("ruth", store(3, stamp(900, "ruth"))));
        let out = alan.handle(170, msg("tom", store(4, stamp(500, "tom"))));
        assert!(matches!(&out[0], Effect::Note(n) if n.starts_with("drops")));
        assert_eq!(alan.count(), 3);
    }

    #[test]
    fn too_few_answers_and_the_customer_hears_sorry() {
        let mut ruth = Register::new("ruth", &SHOPS, 5, (2, 2), 300);
        ruth.handle(0, msg("customer", Msg::Sell(1)));
        let out = ruth.handle(300, Input::Timer(1));
        let why = "1 of 2 shops answered".to_string();
        assert_eq!(sent(&out), vec![("customer".into(), Msg::Sorry(why))]);
    }
}
