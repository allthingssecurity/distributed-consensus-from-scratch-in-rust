//! Chapter 1's node: a shop's till, and the ledger book at Ruth's shop.
//!
//! The shops' first rule, before any of the book's ideas: Ruth's shop keeps
//! the book, which says how many sacks of flour are left. A customer at
//! Ruth's till is served from the book. A customer at another shop's till
//! waits while the till texts Ruth's shop "any flour left?"; if the answer
//! is more than none, the till sells and texts "sold 1" for the book. If no
//! answer comes in time, the till turns the customer away, or sells
//! anyway from what it last heard, as its shop has chosen.

use std::fmt;

use crate::node::{Effect, Input, Millis, Node, NodeId};

/// What the tills, the book and the customers say to each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// customer to till
    Buy,
    /// till to the book
    Ask,
    /// the book's answer: sacks left
    Left(i64),
    /// till to the book, after a sale
    Sold,
    /// till to customer
    Here,
    /// till to customer, with the reason
    Sorry(&'static str),
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Buy => write!(f, "a sack of flour, please"),
            Msg::Ask => write!(f, "any flour left?"),
            Msg::Left(n) => write!(f, "{n} left"),
            Msg::Sold => write!(f, "sold 1"),
            Msg::Here => write!(f, "one sack is yours"),
            Msg::Sorry(why) => write!(f, "sorry, {why}"),
        }
    }
}

/// What a till does when the book's answer does not come in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsure {
    /// turn the customer away: no wrong sale, but no sale
    TurnAway,
    /// sell if the last count it heard was more than none
    SellAnyway,
}

pub struct Till {
    /// the shop that keeps the book ("ruth")
    book_shop: NodeId,
    /// shops this till also texts "sold 1" after each sale (chapter 2)
    tell: Vec<NodeId>,
    /// Some(sacks left) at the shop that keeps the book
    book: Option<i64>,
    /// the count this till last heard
    last_heard: i64,
    /// sacks this till sold
    sacks_sold: u32,
    /// the customer waiting, and the number of the timer set for them
    waiting: Option<(NodeId, u64)>,
    timers: u64,
    /// how long a customer waits for the book's answer
    patience: Millis,
    unsure: Unsure,
}

impl Till {
    /// The till at the shop that keeps the book, which starts at `sacks`.
    pub fn book(sacks: i64) -> Till {
        let mut t = Till::new("", sacks, 0, Unsure::TurnAway);
        t.book = Some(sacks);
        t
    }

    /// A till at another shop: it asks `book_shop`, whose book this
    /// morning said `sacks`, and waits `patience` milliseconds.
    pub fn new(
        book_shop: &str,
        sacks: i64,
        patience: Millis,
        unsure: Unsure,
    ) -> Till {
        Till {
            book_shop: book_shop.to_string(),
            tell: Vec::new(),
            book: None,
            last_heard: sacks,
            sacks_sold: 0,
            waiting: None,
            timers: 0,
            patience,
            unsure,
        }
    }

    /// The same till, also texting "sold 1" to each of `shops` after a
    /// sale (chapter 2: every shop hears of every sale).
    pub fn telling(mut self, shops: &[&str]) -> Till {
        self.tell = shops.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn sacks_sold(&self) -> u32 {
        self.sacks_sold
    }

    pub fn book_count(&self) -> Option<i64> {
        self.book
    }

    /// Hand a sack over, and text the book unless this is the book's shop.
    fn sell(&mut self, customer: NodeId) -> Vec<Effect<Msg>> {
        self.sacks_sold += 1;
        let mut out = vec![Effect::Send {
            to: customer,
            msg: Msg::Here,
        }];
        match &mut self.book {
            Some(n) => {
                *n -= 1;
                out.push(Effect::Note(format!("book: {} left", *n)));
            }
            None => {
                let to = self.book_shop.clone();
                out.push(Effect::Send { to, msg: Msg::Sold });
            }
        }
        for shop in &self.tell {
            let to = shop.clone();
            out.push(Effect::Send { to, msg: Msg::Sold });
        }
        out
    }

    fn sorry(to: NodeId, why: &'static str) -> Vec<Effect<Msg>> {
        vec![Effect::Send {
            to,
            msg: Msg::Sorry(why),
        }]
    }

    /// A customer asks for a sack.
    fn customer(&mut self, who: NodeId) -> Vec<Effect<Msg>> {
        if let Some(n) = self.book {
            // the book is here: no one to ask
            return if n > 0 {
                self.sell(who)
            } else {
                Till::sorry(who, "none left")
            };
        }
        if self.waiting.is_some() {
            return Till::sorry(who, "one customer at a time");
        }
        self.timers += 1;
        self.waiting = Some((who, self.timers));
        vec![
            Effect::Send {
                to: self.book_shop.clone(),
                msg: Msg::Ask,
            },
            Effect::SetTimer {
                id: self.timers,
                after: self.patience,
            },
        ]
    }

    /// The book's answer arrives.
    fn answer(&mut self, left: i64) -> Vec<Effect<Msg>> {
        let Some((who, _)) = self.waiting.take() else {
            let note = "nobody waiting: the answer came too late";
            return vec![Effect::Note(note.to_string())];
        };
        self.last_heard = left;
        if left > 0 {
            self.last_heard -= 1;
            self.sell(who)
        } else {
            Till::sorry(who, "none left")
        }
    }

    /// The customer's timer fires: no answer came in time.
    fn gave_up(&mut self, id: u64) -> Vec<Effect<Msg>> {
        match self.waiting.take() {
            Some((who, timer)) if timer == id => match self.unsure {
                Unsure::TurnAway => Till::sorry(who, "no answer from the book"),
                Unsure::SellAnyway if self.last_heard > 0 => {
                    self.last_heard -= 1;
                    self.sell(who)
                }
                Unsure::SellAnyway => Till::sorry(who, "none left"),
            },
            // an old timer, for a customer already served
            other => {
                self.waiting = other;
                vec![]
            }
        }
    }
}

impl Node for Till {
    type Msg = Msg;

    fn handle(&mut self, _now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        match input {
            Input::Start => vec![],
            Input::Message { from, msg } => match msg {
                Msg::Buy => self.customer(from),
                Msg::Ask => {
                    // only the book's shop answers; it says what it holds
                    match self.book {
                        Some(n) => vec![Effect::Send {
                            to: from,
                            msg: Msg::Left(n),
                        }],
                        None => vec![],
                    }
                }
                Msg::Left(n) => self.answer(n),
                Msg::Sold => match &mut self.book {
                    Some(n) => {
                        *n -= 1;
                        vec![Effect::Note(format!("book: {} left", *n))]
                    }
                    None => vec![],
                },
                Msg::Here | Msg::Sorry(_) => vec![],
            },
            Input::Timer(id) => self.gave_up(id),
        }
    }

    fn status(&self) -> String {
        match self.book {
            Some(n) => {
                format!("book says {n} left; sold {}", self.sacks_sold)
            }
            None => format!("sold {}", self.sacks_sold),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(from: &str, msg: Msg) -> Input<Msg> {
        Input::Message {
            from: from.into(),
            msg,
        }
    }

    #[test]
    fn the_book_shop_sells_from_the_book() {
        let mut ruth = Till::book(1);
        let out = ruth.handle(0, msg("customer", Msg::Buy));
        assert_eq!(
            out[0],
            Effect::Send {
                to: "customer".into(),
                msg: Msg::Here
            }
        );
        assert_eq!(ruth.book_count(), Some(0));
        let out = ruth.handle(0, msg("customer", Msg::Buy));
        assert_eq!(
            out,
            vec![Effect::Send {
                to: "customer".into(),
                msg: Msg::Sorry("none left")
            }]
        );
    }

    #[test]
    fn a_till_asks_then_sells_and_tells_the_book() {
        let mut tom = Till::new("ruth", 1, 300, Unsure::TurnAway);
        let out = tom.handle(0, msg("customer", Msg::Buy));
        assert_eq!(
            out,
            vec![
                Effect::Send {
                    to: "ruth".into(),
                    msg: Msg::Ask
                },
                Effect::SetTimer { id: 1, after: 300 },
            ]
        );
        let out = tom.handle(120, msg("ruth", Msg::Left(1)));
        assert_eq!(
            out,
            vec![
                Effect::Send {
                    to: "customer".into(),
                    msg: Msg::Here
                },
                Effect::Send {
                    to: "ruth".into(),
                    msg: Msg::Sold
                },
            ]
        );
        // the timer fires later and finds nobody waiting
        assert!(tom.handle(300, Input::Timer(1)).is_empty());
        assert_eq!(tom.sacks_sold(), 1);
    }

    #[test]
    fn no_answer_turn_away_or_sell_anyway() {
        let mut tom = Till::new("ruth", 1, 300, Unsure::TurnAway);
        tom.handle(0, msg("customer", Msg::Buy));
        let out = tom.handle(300, Input::Timer(1));
        assert_eq!(
            out,
            vec![Effect::Send {
                to: "customer".into(),
                msg: Msg::Sorry("no answer from the book")
            }]
        );
        let mut alan = Till::new("ruth", 1, 300, Unsure::SellAnyway);
        alan.handle(0, msg("customer", Msg::Buy));
        let out = alan.handle(300, Input::Timer(1));
        assert_eq!(
            out[1],
            Effect::Send {
                to: "ruth".into(),
                msg: Msg::Sold
            }
        );
        assert_eq!(alan.sacks_sold(), 1);
    }

    #[test]
    fn a_duplicated_sale_counts_twice_in_the_book() {
        let mut ruth = Till::book(1);
        ruth.handle(0, msg("tom", Msg::Sold));
        ruth.handle(10, msg("tom", Msg::Sold));
        assert_eq!(ruth.book_count(), Some(-1));
    }

    #[test]
    fn a_late_answer_finds_nobody_waiting() {
        let mut tom = Till::new("ruth", 1, 300, Unsure::TurnAway);
        tom.handle(0, msg("customer", Msg::Buy));
        tom.handle(300, Input::Timer(1));
        let out = tom.handle(800, msg("ruth", Msg::Left(1)));
        assert!(matches!(&out[..], [Effect::Note(_)]));
        assert_eq!(tom.sacks_sold(), 0);
    }

    #[test]
    fn a_telling_till_texts_every_shop_after_a_sale() {
        let mut ruth = Till::book(1).telling(&["tom", "alan"]);
        let out = ruth.handle(90, msg("customer", Msg::Buy));
        let sent: Vec<&str> = out
            .iter()
            .filter_map(|e| match e {
                Effect::Send { to, msg: Msg::Sold } => Some(to.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(sent, ["tom", "alan"]);
        // a till that is not the book's hears "sold 1" and does nothing
        let mut alan = Till::new("ruth", 1, 300, Unsure::TurnAway);
        assert!(alan.handle(150, msg("ruth", Msg::Sold)).is_empty());
    }
}
