//! Chapter 4: Raft's election (Ongaro and Ousterhout, 2014, [P]; Ongaro's
//! thesis, 2014, [T]). One book-keeper per term: terms, RequestVote, one
//! vote per term, the up-to-date rule, randomised election timeouts, and
//! the two additions that keep elections going on a bad network, PreVote
//! ([T] §9.6) and CheckQuorum ([T] §6.2, etcd's name).
//!
//!   node.rs       the Raft node: a sans-I/O state machine
//!   scenarios.rs  `quorate sim --scenario election` and the others
//!   net.rs        `quorate raft`: three nodes over UDP, on one Mac or
//!                 on the world lab's machines

pub mod net;
pub mod node;
pub mod scenarios;

use std::fmt;

use crate::json::Json;
use crate::maelstrom::{Wire, int, kind};

/// A term: the number of a book-keeper's period in office. It only ever
/// goes up.
pub type Term = u64;

/// A ledger line's number, counted from 1 as the Raft paper counts it.
pub type Index = u64;

/// The messages of Raft's election.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// [P] Fig. 2: a candidate asks for a vote in `term`; the last two
    /// fields describe its ledger's last line (0 and 0 for an empty one)
    RequestVote {
        term: Term,
        last_log_index: Index,
        last_log_term: Term,
    },
    /// the answer, with the voter's own term
    Vote { term: Term, granted: bool },
    /// [T] §9.6: "would you vote for me in `term`?" Nobody's term changes
    PreVote {
        term: Term,
        last_log_index: Index,
        last_log_term: Term,
    },
    /// the answer to a PreVote, for the term it asked about
    PreVoteReply { term: Term, granted: bool },
    /// the book-keeper's regular message: I am still here, in `term`
    Heartbeat { term: Term },
    /// a follower's answer to a heartbeat, with its own term
    HeartbeatReply { term: Term },
}

impl Msg {
    /// The heartbeats and their replies: many, and all alike, so the
    /// simulator's trace leaves them out (`Sim::hide_messages`).
    pub fn is_heartbeat(&self) -> bool {
        matches!(self, Msg::Heartbeat { .. } | Msg::HeartbeatReply { .. })
    }
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let yes = |g: &bool| if *g { "granted" } else { "refused" };
        match self {
            Msg::RequestVote {
                term,
                last_log_index,
                last_log_term,
            } => write!(
                f,
                "RequestVote term {term}, last_log_index {last_log_index}, \
                 last_log_term {last_log_term}"
            ),
            Msg::Vote { term, granted } => {
                write!(f, "vote {}, term {term}", yes(granted))
            }
            Msg::PreVote {
                term,
                last_log_index,
                last_log_term,
            } => write!(
                f,
                "PreVote for term {term}, last_log_index {last_log_index}, \
                 last_log_term {last_log_term}"
            ),
            Msg::PreVoteReply { term, granted } => {
                write!(f, "pre-vote {} for term {term}", yes(granted))
            }
            Msg::Heartbeat { term } => write!(f, "heartbeat, term {term}"),
            Msg::HeartbeatReply { term } => {
                write!(f, "heartbeat reply, term {term}")
            }
        }
    }
}

fn num(body: &Json, key: &str) -> Result<u64, String> {
    let n = int(body, key)?;
    u64::try_from(n).map_err(|_| format!("{key:?}: {n} is below 0"))
}

fn yes(body: &Json, key: &str) -> Result<bool, String> {
    match body.get(key) {
        Some(Json::Bool(b)) => Ok(*b),
        _ => Err(format!("no true or false {key:?}")),
    }
}

impl Wire for Msg {
    fn from_json(body: &Json) -> Result<Msg, String> {
        let msg = match kind(body)? {
            "request_vote" => Msg::RequestVote {
                term: num(body, "term")?,
                last_log_index: num(body, "last_log_index")?,
                last_log_term: num(body, "last_log_term")?,
            },
            "vote" => Msg::Vote {
                term: num(body, "term")?,
                granted: yes(body, "vote_granted")?,
            },
            "pre_vote" => Msg::PreVote {
                term: num(body, "term")?,
                last_log_index: num(body, "last_log_index")?,
                last_log_term: num(body, "last_log_term")?,
            },
            "pre_vote_reply" => Msg::PreVoteReply {
                term: num(body, "term")?,
                granted: yes(body, "vote_granted")?,
            },
            "heartbeat" => Msg::Heartbeat {
                term: num(body, "term")?,
            },
            "heartbeat_reply" => Msg::HeartbeatReply {
                term: num(body, "term")?,
            },
            other => return Err(format!("unknown type {other:?}")),
        };
        Ok(msg)
    }

    fn to_json(&self) -> Json {
        let n = |v: &u64| Json::Int(*v as i64);
        let pairs = match self {
            Msg::RequestVote {
                term,
                last_log_index,
                last_log_term,
            }
            | Msg::PreVote {
                term,
                last_log_index,
                last_log_term,
            } => {
                let kind = match self {
                    Msg::PreVote { .. } => "pre_vote",
                    _ => "request_vote",
                };
                vec![
                    ("type", Json::str(kind)),
                    ("term", n(term)),
                    ("last_log_index", n(last_log_index)),
                    ("last_log_term", n(last_log_term)),
                ]
            }
            Msg::Vote { term, granted }
            | Msg::PreVoteReply { term, granted } => {
                let kind = match self {
                    Msg::Vote { .. } => "vote",
                    _ => "pre_vote_reply",
                };
                vec![
                    ("type", Json::str(kind)),
                    ("term", n(term)),
                    ("vote_granted", Json::Bool(*granted)),
                ]
            }
            Msg::Heartbeat { term } => {
                vec![("type", Json::str("heartbeat")), ("term", n(term))]
            }
            Msg::HeartbeatReply { term } => {
                vec![("type", Json::str("heartbeat_reply")), ("term", n(term))]
            }
        };
        Json::obj(pairs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_goes_out_and_back_as_json() {
        let all = [
            Msg::RequestVote {
                term: 2,
                last_log_index: 3,
                last_log_term: 2,
            },
            Msg::Vote {
                term: 2,
                granted: true,
            },
            Msg::PreVote {
                term: 4,
                last_log_index: 0,
                last_log_term: 0,
            },
            Msg::PreVoteReply {
                term: 4,
                granted: false,
            },
            Msg::Heartbeat { term: 1 },
            Msg::HeartbeatReply { term: 1 },
        ];
        for m in all {
            let text = m.to_json().to_string();
            let back = Msg::from_json(&Json::parse(&text).unwrap());
            assert_eq!(back, Ok(m), "{text}");
        }
    }

    #[test]
    fn bad_bodies_are_refused_not_panics() {
        for bad in [
            r#"{"type":"request_vote","term":-1,"last_log_index":0,"last_log_term":0}"#,
            r#"{"type":"vote","term":1}"#,
            r#"{"type":"vote","term":1,"vote_granted":3}"#,
            r#"{"type":"elect_me"}"#,
            r#"{"term":1}"#,
        ] {
            assert!(
                Msg::from_json(&Json::parse(bad).unwrap()).is_err(),
                "{bad}"
            );
        }
    }
}
