//! Chapter 3: a grow-only counter, the smallest CRDT.
//!
//! Every shop keeps one count per shop: how many sacks that shop has sold.
//! A shop only ever raises its own entry. Two copies merge entry by entry,
//! keeping the larger of each, and the counter's value is the sum of the
//! entries. Merging is the same in any order, and merging a copy twice
//! changes nothing, so copies that have taken in the same sales hold the
//! same counts, however the messages travelled (Shapiro, Preguiça, Baquero
//! and Zawirski, 2011, "Conflict-free Replicated Data Types", the
//! increment-only counter). Maelstrom's `g-counter` workload checks it.

use std::fmt;

use crate::json::Json;
use crate::maelstrom::{Wire, int, kind};
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// One count per shop, in a fixed order of shops.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GCounter {
    counts: Vec<(NodeId, u64)>,
}

impl GCounter {
    /// Every shop's entry at 0.
    pub fn new(shops: &[NodeId]) -> GCounter {
        let counts = shops.iter().map(|s| (s.clone(), 0)).collect();
        GCounter { counts }
    }

    /// One shop's entry (0 for a shop it has never heard of).
    pub fn get(&self, shop: &str) -> u64 {
        let entry = self.counts.iter().find(|(s, _)| s == shop);
        entry.map_or(0, |(_, n)| *n)
    }

    fn set(&mut self, shop: &str, n: u64) {
        match self.counts.iter_mut().find(|(s, _)| s == shop) {
            Some(entry) => entry.1 = n,
            None => self.counts.push((shop.to_string(), n)),
        }
    }

    /// `shop` sold `n` more: only its own entry goes up.
    pub fn add(&mut self, shop: &str, n: u64) {
        self.set(shop, self.get(shop) + n);
    }

    /// Take in another copy: each entry becomes the larger of the two.
    /// The same in any order, and a second merge of the same copy
    /// changes nothing.
    pub fn merge(&mut self, other: &GCounter) {
        for (shop, n) in &other.counts {
            self.set(shop, self.get(shop).max(*n));
        }
    }

    /// The counter's value: the sum of every shop's entry.
    pub fn value(&self) -> u64 {
        self.counts.iter().map(|(_, n)| n).sum()
    }
}

impl fmt::Display for GCounter {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let parts: Vec<String> = self
            .counts
            .iter()
            .map(|(s, n)| format!("{s} {n}"))
            .collect();
        write!(f, "[{}]", parts.join(", "))
    }
}

/// The counter node's messages (Maelstrom's `g-counter` workload, and
/// `merge` between shops).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// a customer's sale: add `delta` sacks to this shop's count
    Add {
        id: i64,
        delta: i64,
    },
    AddOk {
        in_reply_to: i64,
    },
    Read {
        id: i64,
    },
    ReadOk {
        in_reply_to: i64,
        value: u64,
    },
    /// a request this node refuses, with Maelstrom's error code
    Error {
        in_reply_to: i64,
        code: i64,
        text: String,
    },
    /// shop to shop: the sender's whole copy
    Merge {
        counter: GCounter,
    },
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Add { delta, .. } => write!(f, "add {delta}"),
            Msg::AddOk { .. } => write!(f, "added"),
            Msg::Read { .. } => write!(f, "how many sold?"),
            Msg::ReadOk { value, .. } => write!(f, "{value} sold"),
            Msg::Error { code, text, .. } => write!(f, "error {code}: {text}"),
            Msg::Merge { counter } => write!(f, "merge {counter}"),
        }
    }
}

impl Wire for Msg {
    fn from_json(body: &Json) -> Result<Msg, String> {
        let msg = match kind(body)? {
            "add" => Msg::Add {
                id: int(body, "msg_id")?,
                delta: int(body, "delta")?,
            },
            "read" => Msg::Read {
                id: int(body, "msg_id")?,
            },
            "merge" => {
                let Some(Json::Obj(map)) = body.get("counts") else {
                    return Err("no object \"counts\"".to_string());
                };
                let mut counter = GCounter::default();
                for (shop, n) in map {
                    let n = n.as_i64().and_then(|n| u64::try_from(n).ok());
                    let n = n.ok_or("a count is not a whole number")?;
                    counter.set(shop, n);
                }
                Msg::Merge { counter }
            }
            other => return Err(format!("unknown type {other:?}")),
        };
        Ok(msg)
    }

    fn to_json(&self) -> Json {
        let ok = |kind: &str, id: &i64| {
            vec![("type", Json::str(kind)), ("in_reply_to", Json::Int(*id))]
        };
        let pairs = match self {
            Msg::Add { id, delta } => vec![
                ("type", Json::str("add")),
                ("msg_id", Json::Int(*id)),
                ("delta", Json::Int(*delta)),
            ],
            Msg::AddOk { in_reply_to } => ok("add_ok", in_reply_to),
            Msg::Read { id } => {
                vec![("type", Json::str("read")), ("msg_id", Json::Int(*id))]
            }
            Msg::ReadOk { in_reply_to, value } => {
                let mut p = ok("read_ok", in_reply_to);
                p.push(("value", Json::Int(*value as i64)));
                p
            }
            Msg::Error {
                in_reply_to,
                code,
                text,
            } => {
                let mut p = ok("error", in_reply_to);
                p.push(("code", Json::Int(*code)));
                p.push(("text", Json::str(text)));
                p
            }
            Msg::Merge { counter } => {
                let counts = counter
                    .counts
                    .iter()
                    .map(|(s, n)| (s.as_str(), Json::Int(*n as i64)));
                vec![
                    ("type", Json::str("merge")),
                    ("counts", Json::obj(counts.collect())),
                ]
            }
        };
        Json::obj(pairs)
    }
}

/// Maelstrom's error code for a request it should never have sent.
const MALFORMED: i64 = 12;

/// One shop's counter node.
pub struct Counter {
    me: NodeId,
    peers: Vec<NodeId>,
    counter: GCounter,
    every: Millis,
}

impl Counter {
    /// `me` among `all` the shops; it sends its copy every `every` ms.
    pub fn new(me: &str, all: &[NodeId], every: Millis) -> Counter {
        Counter {
            me: me.to_string(),
            peers: all.iter().filter(|n| *n != me).cloned().collect(),
            counter: GCounter::new(all),
            every,
        }
    }

    pub fn counter(&self) -> &GCounter {
        &self.counter
    }

    /// A sale of `delta` sacks, from the customer's message `id`.
    fn add(&mut self, id: i64, delta: i64) -> Msg {
        // Shapiro et al. (2011): an increment-only counter only goes up.
        // Merging keeps the larger of each entry, so a lowered entry would
        // be raised again by the next older copy: refuse it here.
        let Ok(n) = u64::try_from(delta) else {
            let text = format!("refused add {delta}: the count only grows");
            return Msg::Error {
                in_reply_to: id,
                code: MALFORMED,
                text,
            };
        };
        self.counter.add(&self.me, n);
        Msg::AddOk { in_reply_to: id }
    }
}

impl Node for Counter {
    type Msg = Msg;

    fn handle(&mut self, _now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let (from, msg) = match input {
            Input::Start => {
                let first = Effect::SetTimer {
                    id: 1,
                    after: self.every,
                };
                return vec![first];
            }
            Input::Timer(_) => {
                // every round: the whole copy to every other shop
                let mut out: Vec<Effect<Msg>> = self
                    .peers
                    .iter()
                    .map(|p| Effect::Send {
                        to: p.clone(),
                        msg: Msg::Merge {
                            counter: self.counter.clone(),
                        },
                    })
                    .collect();
                out.push(Effect::SetTimer {
                    id: 1,
                    after: self.every,
                });
                return out;
            }
            Input::Message { from, msg } => (from, msg),
        };
        let reply = match msg {
            Msg::Add { id, delta } => {
                let reply = self.add(id, delta);
                if let Msg::Error { text, .. } = &reply {
                    let note = Effect::Note(text.clone());
                    let send = Effect::Send {
                        to: from,
                        msg: reply,
                    };
                    return vec![note, send];
                }
                reply
            }
            Msg::Read { id } => Msg::ReadOk {
                in_reply_to: id,
                value: self.counter.value(),
            },
            Msg::Merge { counter } => {
                self.counter.merge(&counter);
                return vec![];
            }
            _ => return vec![],
        };
        vec![Effect::Send {
            to: from,
            msg: reply,
        }]
    }

    fn status(&self) -> String {
        format!("{} = {}", self.counter, self.counter.value())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shops() -> Vec<NodeId> {
        ["ruth", "tom", "alan"].map(String::from).to_vec()
    }

    /// chapter 3's by-hand merge: ruth's copy [3, 1, 0], tom's [2, 4, 0]
    fn copies() -> (GCounter, GCounter) {
        let mut ruth = GCounter::new(&shops());
        ruth.add("ruth", 3);
        ruth.add("tom", 1);
        let mut tom = GCounter::new(&shops());
        tom.add("ruth", 2);
        tom.add("tom", 4);
        (ruth, tom)
    }

    #[test]
    fn merge_keeps_the_larger_of_each_entry() {
        let (mut ruth, tom) = copies();
        assert_eq!(ruth.value(), 4);
        assert_eq!(tom.value(), 6);
        ruth.merge(&tom);
        assert_eq!(ruth.to_string(), "[ruth 3, tom 4, alan 0]");
        assert_eq!(ruth.value(), 7);
    }

    #[test]
    fn any_order_and_twice_give_the_same() {
        let (ruth, tom) = copies();
        let mut a = ruth.clone();
        a.merge(&tom);
        let mut b = tom.clone();
        b.merge(&ruth);
        assert_eq!(a, b);
        // a copy that arrives twice changes nothing the second time
        let once = a.clone();
        a.merge(&tom);
        assert_eq!(a, once);
    }

    #[test]
    fn a_negative_add_is_refused() {
        let mut c = Counter::new("ruth", &shops(), 100);
        let add = |id, delta| Input::Message {
            from: "customer".into(),
            msg: Msg::Add { id, delta },
        };
        c.handle(0, add(1, 2));
        let out = c.handle(0, add(2, -1));
        assert_eq!(
            out[0],
            Effect::Note("refused add -1: the count only grows".into())
        );
        assert_eq!(c.counter().value(), 2);
    }

    #[test]
    fn merge_crosses_maelstrom() {
        let (ruth, _) = copies();
        let m = Msg::Merge { counter: ruth };
        let line = m.to_json().to_string();
        assert_eq!(
            line,
            r#"{"counts":{"alan":0,"ruth":3,"tom":1},"type":"merge"}"#
        );
        let back = Msg::from_json(&Json::parse(&line).unwrap()).unwrap();
        let Msg::Merge { counter } = back else {
            panic!("not a merge");
        };
        assert_eq!(counter.value(), 4);
    }
}
