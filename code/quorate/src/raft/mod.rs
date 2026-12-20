//! Chapter 4: Raft's election (Ongaro and Ousterhout, 2014, [P]; Ongaro's
//! thesis, 2014, [T]). One book-keeper per term: terms, RequestVote, one
//! vote per term, the up-to-date rule, randomised election timeouts, and
//! the two additions that keep elections going on a bad network, PreVote
//! ([T] §9.6) and CheckQuorum ([T] §6.2, etcd's name).
//!
//! Chapter 5: the ledger. AppendEntries and its consistency check, the
//! commit rule (own term only), the blank line a new leader writes, and a
//! key-value store built from the committed lines.
//!
//!   node.rs       the Raft node: a sans-I/O state machine
//!   kv.rs         the key-value store the committed lines build
//!   scenarios.rs  `quorate sim --scenario election` and the others
//!   ledger.rs     chapter 5's scenarios: `append`, `figure-8`, ...
//!   net.rs        `quorate raft`: three nodes over UDP, on one Mac or
//!                 on the world lab's machines

pub mod kv;
pub mod ledger;
pub mod net;
pub mod node;
pub mod scenarios;

use std::fmt;

use crate::json::Json;
use crate::maelstrom::{Wire, int, kind};
use crate::node::NodeId;
use kv::Kv;

/// A term: the number of a book-keeper's period in office. It only ever
/// goes up.
pub type Term = u64;

/// A ledger line's number, counted from 1 as the Raft paper counts it.
pub type Index = u64;

/// One ledger line: the term it was written in, and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub term: Term,
    /// a customer's request, or None for a blank line (the no-op)
    pub cmd: Option<Cmd>,
}

/// A customer's request as a ledger line keeps it: who asked, the shop
/// they asked at (which answers them), and the request itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub client: NodeId,
    pub at: NodeId,
    pub req: Kv,
}

/// The messages of Raft's election and log, and the customers' requests.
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
    /// [P] Fig. 2: the leader's lines for one shop. `prev_log_index` and
    /// `prev_log_term` name the line just before `entries`; with no
    /// entries it is a heartbeat
    AppendEntries {
        term: Term,
        prev_log_index: Index,
        prev_log_term: Term,
        entries: Vec<Entry>,
        leader_commit: Index,
    },
    /// the answer, with the shop's own term. Accepted: the shop's ledger
    /// matches the leader's up to `match_index`. Refused: it may match
    /// up to `match_index` at most, so the leader tries from the line after
    AppendReply {
        term: Term,
        success: bool,
        match_index: Index,
    },
    /// a customer's request (`read`, `write`, `cas`) or its answer, in
    /// Maelstrom's `lin-kv` words (chapter 3's naive store's messages)
    Kv(Kv),
    /// a follower passes a customer's request on to the leader
    Forward { client: NodeId, req: Kv },
    /// the leader passes the answer back to the shop the customer is at
    Answer { client: NodeId, reply: Kv },
}

impl Msg {
    /// The heartbeats (appends with no lines) and accepted appends'
    /// replies: many, and all alike, so the simulator's trace leaves them
    /// out (`Sim::hide_messages`). A refused append's reply is shown.
    pub fn is_heartbeat(&self) -> bool {
        match self {
            Msg::AppendEntries { entries, .. } => entries.is_empty(),
            Msg::AppendReply { success, .. } => *success,
            _ => false,
        }
    }
}

impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "t{}", self.term)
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
            Msg::AppendEntries {
                term,
                prev_log_index,
                prev_log_term,
                entries,
                leader_commit,
            } => {
                let lines: Vec<String> =
                    entries.iter().map(|e| e.to_string()).collect();
                write!(
                    f,
                    "AppendEntries term {term}, prev_log_index \
                     {prev_log_index}, prev_log_term {prev_log_term}, \
                     entries [{}], leader_commit {leader_commit}",
                    lines.join(" ")
                )
            }
            Msg::AppendReply {
                term,
                success,
                match_index,
            } => {
                let how = if *success { "accepted" } else { "refused" };
                write!(
                    f,
                    "append {how}, term {term}, match_index {match_index}"
                )
            }
            Msg::Kv(m) => write!(f, "{m}"),
            Msg::Forward { client, req } => {
                write!(f, "for {client}: {req}")
            }
            Msg::Answer { client, reply } => {
                write!(f, "answer for {client}: {reply}")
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
            "append_entries" => Msg::AppendEntries {
                term: num(body, "term")?,
                prev_log_index: num(body, "prev_log_index")?,
                prev_log_term: num(body, "prev_log_term")?,
                entries: entries(body)?,
                leader_commit: num(body, "leader_commit")?,
            },
            "append_reply" => Msg::AppendReply {
                term: num(body, "term")?,
                success: yes(body, "success")?,
                match_index: num(body, "match_index")?,
            },
            "forward" => Msg::Forward {
                client: name(body, "client")?,
                req: Kv::from_json(inner(body, "req")?)?,
            },
            "answer" => Msg::Answer {
                client: name(body, "client")?,
                reply: Kv::from_json(inner(body, "reply")?)?,
            },
            _ => Msg::Kv(Kv::from_json(body)?),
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
            Msg::AppendEntries {
                term,
                prev_log_index,
                prev_log_term,
                entries,
                leader_commit,
            } => vec![
                ("type", Json::str("append_entries")),
                ("term", n(term)),
                ("prev_log_index", n(prev_log_index)),
                ("prev_log_term", n(prev_log_term)),
                ("entries", Json::Arr(entries.iter().map(line).collect())),
                ("leader_commit", n(leader_commit)),
            ],
            Msg::AppendReply {
                term,
                success,
                match_index,
            } => vec![
                ("type", Json::str("append_reply")),
                ("term", n(term)),
                ("success", Json::Bool(*success)),
                ("match_index", n(match_index)),
            ],
            Msg::Kv(m) => return m.to_json(),
            Msg::Forward { client, req } => vec![
                ("type", Json::str("forward")),
                ("client", Json::str(client)),
                ("req", req.to_json()),
            ],
            Msg::Answer { client, reply } => vec![
                ("type", Json::str("answer")),
                ("client", Json::str(client)),
                ("reply", reply.to_json()),
            ],
        };
        Json::obj(pairs)
    }
}

/// A ledger line as JSON: `{"term":4}` for a blank line, and the
/// customer's request with who asked and where for any other.
fn line(e: &Entry) -> Json {
    let mut pairs = vec![("term", Json::Int(e.term as i64))];
    if let Some(c) = &e.cmd {
        pairs.push(("client", Json::str(&c.client)));
        pairs.push(("at", Json::str(&c.at)));
        pairs.push(("req", c.req.to_json()));
    }
    Json::obj(pairs)
}

fn entries(body: &Json) -> Result<Vec<Entry>, String> {
    let list = body.get("entries").and_then(Json::as_arr);
    let list = list.ok_or("no list \"entries\"")?;
    let mut out = Vec::new();
    for e in list {
        let cmd = match e.get("req") {
            None => None,
            Some(req) => Some(Cmd {
                client: name(e, "client")?,
                at: name(e, "at")?,
                req: Kv::from_json(req)?,
            }),
        };
        out.push(Entry {
            term: num(e, "term")?,
            cmd,
        });
    }
    Ok(out)
}

fn name(body: &Json, key: &str) -> Result<NodeId, String> {
    match body.get(key).and_then(Json::as_str) {
        Some(s) => Ok(s.to_string()),
        None => Err(format!("no name {key:?}")),
    }
}

fn inner<'a>(body: &'a Json, key: &str) -> Result<&'a Json, String> {
    body.get(key).ok_or_else(|| format!("no {key:?}"))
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
            Msg::AppendEntries {
                term: 4,
                prev_log_index: 1,
                prev_log_term: 1,
                entries: vec![
                    Entry { term: 2, cmd: None },
                    Entry {
                        term: 4,
                        cmd: Some(Cmd {
                            client: "c1".into(),
                            at: "n1".into(),
                            req: Kv::Write {
                                id: 3,
                                key: 1,
                                value: 5,
                            },
                        }),
                    },
                ],
                leader_commit: 1,
            },
            Msg::AppendReply {
                term: 4,
                success: false,
                match_index: 1,
            },
            Msg::Kv(Kv::Read { id: 2, key: 0 }),
            Msg::Forward {
                client: "c4".into(),
                req: Kv::Cas {
                    id: 7,
                    key: 0,
                    from: 1,
                    to: 2,
                },
            },
            Msg::Answer {
                client: "c4".into(),
                reply: Kv::Error {
                    in_reply_to: 7,
                    code: 22,
                    text: "it is 3, not 1".into(),
                },
            },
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
            r#"{"type":"append_entries","term":1,"prev_log_index":0,"prev_log_term":0,"entries":[{"term":-1}],"leader_commit":0}"#,
            r#"{"type":"forward","client":"c1","req":{"type":"read"}}"#,
        ] {
            assert!(
                Msg::from_json(&Json::parse(bad).unwrap()).is_err(),
                "{bad}"
            );
        }
    }
}
