//! Chapter 3: gossip, so every shop ends up holding every slip.
//!
//! A customer at any shop hands in a slip with a number on it (Maelstrom's
//! `broadcast` workload: "broadcast 7"). The shop keeps it at once and says
//! so. Then, round after round, every shop sends each other shop the slips
//! it has not yet heard that shop has. A shop that receives slips keeps the
//! new ones and answers with the numbers it now holds, so the sender stops
//! sending them. A lost message is sent again next round: nothing is ever
//! given up on, so once the network is whole again every shop holds every
//! slip.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::json::Json;
use crate::maelstrom::{Wire, int, ints, kind};
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// The gossip node's messages. `id` is the asker's message number, and
/// `in_reply_to` the number of the message being answered (Maelstrom's
/// `msg_id` and `in_reply_to`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// a customer hands in a slip
    Broadcast {
        id: i64,
        slip: i64,
    },
    BroadcastOk {
        in_reply_to: i64,
    },
    /// a customer asks which slips the shop holds
    Read {
        id: i64,
    },
    ReadOk {
        in_reply_to: i64,
        slips: Vec<i64>,
    },
    /// Maelstrom says which nodes it suggests each node talks to; this
    /// node talks to all of them, so it only answers
    Topology {
        id: i64,
    },
    TopologyOk {
        in_reply_to: i64,
    },
    /// shop to shop: slips the receiver may not have
    Gossip {
        slips: Vec<i64>,
    },
    /// the answer: these slips are now held here
    GossipOk {
        slips: Vec<i64>,
    },
}

/// "1, 2, 5"
fn list(slips: &[i64]) -> String {
    let s: Vec<String> = slips.iter().map(i64::to_string).collect();
    s.join(", ")
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Broadcast { slip, .. } => write!(f, "keep slip {slip}"),
            Msg::BroadcastOk { .. } => write!(f, "slip kept"),
            Msg::Read { .. } => write!(f, "which slips?"),
            Msg::ReadOk { slips, .. } => write!(f, "slips {}", list(slips)),
            Msg::Topology { .. } => write!(f, "topology"),
            Msg::TopologyOk { .. } => write!(f, "topology noted"),
            Msg::Gossip { slips } => write!(f, "gossip: slips {}", list(slips)),
            Msg::GossipOk { slips } => write!(f, "now holds {}", list(slips)),
        }
    }
}

impl Wire for Msg {
    fn from_json(body: &Json) -> Result<Msg, String> {
        let msg = match kind(body)? {
            "broadcast" => Msg::Broadcast {
                id: int(body, "msg_id")?,
                slip: int(body, "message")?,
            },
            "read" => Msg::Read {
                id: int(body, "msg_id")?,
            },
            "topology" => Msg::Topology {
                id: int(body, "msg_id")?,
            },
            "gossip" => Msg::Gossip {
                slips: ints(body, "slips")?,
            },
            "gossip_ok" => Msg::GossipOk {
                slips: ints(body, "slips")?,
            },
            other => return Err(format!("unknown type {other:?}")),
        };
        Ok(msg)
    }

    fn to_json(&self) -> Json {
        let ok = |kind: &str, id: &i64| {
            vec![("type", Json::str(kind)), ("in_reply_to", Json::Int(*id))]
        };
        let nums =
            |s: &[i64]| Json::Arr(s.iter().map(|n| Json::Int(*n)).collect());
        let pairs = match self {
            Msg::Broadcast { id, slip } => vec![
                ("type", Json::str("broadcast")),
                ("msg_id", Json::Int(*id)),
                ("message", Json::Int(*slip)),
            ],
            Msg::BroadcastOk { in_reply_to } => ok("broadcast_ok", in_reply_to),
            Msg::Read { id } => {
                vec![("type", Json::str("read")), ("msg_id", Json::Int(*id))]
            }
            Msg::ReadOk { in_reply_to, slips } => {
                let mut p = ok("read_ok", in_reply_to);
                p.push(("messages", nums(slips)));
                p
            }
            Msg::Topology { id } => {
                vec![
                    ("type", Json::str("topology")),
                    ("msg_id", Json::Int(*id)),
                ]
            }
            Msg::TopologyOk { in_reply_to } => ok("topology_ok", in_reply_to),
            Msg::Gossip { slips } => {
                vec![("type", Json::str("gossip")), ("slips", nums(slips))]
            }
            Msg::GossipOk { slips } => {
                vec![("type", Json::str("gossip_ok")), ("slips", nums(slips))]
            }
        };
        Json::obj(pairs)
    }
}

/// One shop's gossip node.
pub struct Gossip {
    peers: Vec<NodeId>,
    /// every slip this shop holds
    slips: BTreeSet<i64>,
    /// for each other shop, the slips it is known to hold
    known: BTreeMap<NodeId, BTreeSet<i64>>,
    /// milliseconds between rounds
    every: Millis,
}

/// The one timer the node sets: the next round.
const ROUND: u64 = 1;

impl Gossip {
    /// `me` among `all` the shops, a round every `every` milliseconds.
    pub fn new(me: &str, all: &[NodeId], every: Millis) -> Gossip {
        let peers: Vec<NodeId> =
            all.iter().filter(|n| *n != me).cloned().collect();
        let known = peers.iter().map(|p| (p.clone(), BTreeSet::new()));
        Gossip {
            known: known.collect(),
            peers,
            slips: BTreeSet::new(),
            every,
        }
    }

    pub fn slips(&self) -> &BTreeSet<i64> {
        &self.slips
    }

    /// One round: send every other shop the slips it is not known to
    /// hold, then wait for the next round.
    fn round(&mut self) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        for peer in &self.peers {
            let known = &self.known[peer];
            let missing: Vec<i64> =
                self.slips.difference(known).copied().collect();
            if !missing.is_empty() {
                let msg = Msg::Gossip { slips: missing };
                out.push(Effect::Send {
                    to: peer.clone(),
                    msg,
                });
            }
        }
        out.push(Effect::SetTimer {
            id: ROUND,
            after: self.every,
        });
        out
    }

    /// `peer` holds `slips`: never send it those again.
    fn holds(&mut self, peer: &str, slips: &[i64]) {
        if let Some(known) = self.known.get_mut(peer) {
            known.extend(slips);
        }
    }
}

impl Node for Gossip {
    type Msg = Msg;

    fn handle(&mut self, _now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let (from, msg) = match input {
            Input::Start | Input::Timer(_) => return self.round(),
            Input::Message { from, msg } => (from, msg),
        };
        let reply = match msg {
            Msg::Broadcast { id, slip } => {
                self.slips.insert(slip);
                Msg::BroadcastOk { in_reply_to: id }
            }
            Msg::Read { id } => Msg::ReadOk {
                in_reply_to: id,
                slips: self.slips.iter().copied().collect(),
            },
            Msg::Topology { id } => Msg::TopologyOk { in_reply_to: id },
            Msg::Gossip { slips } => {
                // the sender holds these; so does this shop, from now on
                self.slips.extend(&slips);
                self.holds(&from, &slips);
                Msg::GossipOk { slips }
            }
            Msg::GossipOk { slips } => {
                self.holds(&from, &slips);
                return vec![];
            }
            // replies are for customers; a shop never gets one
            _ => return vec![],
        };
        vec![Effect::Send {
            to: from,
            msg: reply,
        }]
    }

    fn status(&self) -> String {
        let slips: Vec<i64> = self.slips.iter().copied().collect();
        match slips.len() {
            0 => "holds no slips".to_string(),
            1 => format!("holds 1 slip: {}", list(&slips)),
            n => format!("holds {n} slips: {}", list(&slips)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shops() -> Vec<NodeId> {
        ["ruth", "tom", "alan"].map(String::from).to_vec()
    }

    fn sends(out: &[Effect<Msg>]) -> Vec<(String, Msg)> {
        out.iter()
            .filter_map(|e| match e {
                Effect::Send { to, msg } => Some((to.clone(), msg.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_round_sends_what_each_shop_is_missing() {
        let mut ruth = Gossip::new("ruth", &shops(), 100);
        let slip = |id, slip| Input::Message {
            from: "customer".into(),
            msg: Msg::Broadcast { id, slip },
        };
        ruth.handle(0, slip(1, 7));
        ruth.handle(0, slip(2, 9));
        // tom says he holds 7: next round he gets only 9
        let ok = Input::Message {
            from: "tom".into(),
            msg: Msg::GossipOk { slips: vec![7] },
        };
        ruth.handle(10, ok);
        let out = ruth.handle(100, Input::Timer(ROUND));
        assert_eq!(
            sends(&out),
            vec![
                ("tom".into(), Msg::Gossip { slips: vec![9] }),
                ("alan".into(), Msg::Gossip { slips: vec![7, 9] }),
            ]
        );
    }

    #[test]
    fn gossip_is_kept_and_answered() {
        let mut tom = Gossip::new("tom", &shops(), 100);
        let msg = Msg::Gossip { slips: vec![3, 4] };
        let from = "alan".to_string();
        let out = tom.handle(0, Input::Message { from, msg });
        assert_eq!(
            sends(&out),
            vec![("alan".into(), Msg::GossipOk { slips: vec![3, 4] })]
        );
        assert_eq!(tom.status(), "holds 2 slips: 3, 4");
        // alan holds them: tom's next round sends them only to ruth
        let out = tom.handle(100, Input::Timer(ROUND));
        assert_eq!(sends(&out).len(), 1);
    }

    #[test]
    fn maelstrom_bodies_both_ways() {
        let b = Json::parse(r#"{"type":"broadcast","message":42,"msg_id":3}"#)
            .unwrap();
        assert_eq!(Msg::from_json(&b), Ok(Msg::Broadcast { id: 3, slip: 42 }));
        let read = Msg::ReadOk {
            in_reply_to: 4,
            slips: vec![1, 42],
        };
        assert_eq!(
            read.to_json().to_string(),
            r#"{"in_reply_to":4,"messages":[1,42],"type":"read_ok"}"#
        );
        let g = Msg::Gossip { slips: vec![5] };
        assert_eq!(Msg::from_json(&g.to_json()), Ok(g));
        let bad = Json::parse(r#"{"type":"broadcast","msg_id":3}"#).unwrap();
        assert!(Msg::from_json(&bad).is_err());
    }
}
