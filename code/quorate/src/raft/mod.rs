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
//! Chapter 6: the disk, the stock-take sheet and a new shop. Term, vote and
//! ledger are put on disk before any reply, as plain-text records a
//! restarted node reads back (wal.rs); a snapshot (the stock-take sheet)
//! lets a shop throw away the lines before it, and InstallSnapshot sends
//! it to a shop too far behind; a ledger line can name the shops
//! (membership change, one shop at a time, a new shop first a learner).
//!
//!   node.rs       the Raft node: a sans-I/O state machine
//!   kv.rs         the key-value store the committed lines build
//!   scenarios.rs  `quorate sim --scenario election` and the others
//!   ledger.rs     chapter 5's scenarios: `append`, `figure-8`, ...
//!   net.rs        `quorate raft`: three nodes over UDP, on one Mac or
//!                 on the world lab's machines
//!   wal.rs        chapter 6: the disk's records, written and read back
//!   crash.rs      chapter 6's scenarios: `forgot-vote`, `flood`, ...
//!
//! Chapter 7: reads that write no ledger line. ReadIndex and leases are in
//! node.rs (`Reads`); the scenarios that show them are in reads.rs.
//!
//!   reads.rs      chapter 7's scenarios: `stale-read`, `lease-drift`,
//!                 `read-cost`

pub mod crash;
pub mod kv;
pub mod ledger;
pub mod net;
pub mod node;
pub mod reads;
pub mod scenarios;
pub mod wal;

use std::collections::BTreeMap;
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
    /// chapter 6: a line that names the shops (a configuration); each
    /// shop goes by the latest such line in its ledger, committed or not
    pub shops: Option<Shops>,
}

impl Entry {
    /// A blank line of `term`.
    pub fn blank(term: Term) -> Entry {
        Entry {
            term,
            cmd: None,
            shops: None,
        }
    }
}

/// Chapter 6: who is in the co-operative. Voters vote, stand, and count
/// towards a majority; learners are sent every line and do neither
/// ([T] §4.2.1; etcd's word "learner").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shops {
    pub voters: Vec<NodeId>,
    pub learners: Vec<NodeId>,
}

impl Shops {
    pub fn of(voters: &[NodeId]) -> Shops {
        Shops {
            voters: voters.to_vec(),
            learners: Vec::new(),
        }
    }

    pub fn votes(&self, shop: &str) -> bool {
        self.voters.iter().any(|v| v == shop)
    }

    pub fn learns(&self, shop: &str) -> bool {
        self.learners.iter().any(|v| v == shop)
    }

    /// Half the voters, rounded down, plus one.
    pub fn majority(&self) -> usize {
        self.voters.len() / 2 + 1
    }

    /// Every shop the leader sends lines to, voters first.
    pub fn everyone(&self) -> impl Iterator<Item = &NodeId> {
        self.voters.iter().chain(self.learners.iter())
    }
}

/// "ruth tom alan; learner jess"
impl fmt::Display for Shops {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.voters.join(" "))?;
        if !self.learners.is_empty() {
            let s = if self.learners.len() == 1 { "" } else { "s" };
            write!(f, "; learner{s} {}", self.learners.join(" "))?;
        }
        Ok(())
    }
}

/// Chapter 6: a change to the shops, asked of the leader by whoever runs
/// the co-operative (a customer-like request from outside).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// a new shop joins as a learner
    Join(NodeId),
    /// a learner that has caught up becomes a voter
    Promote(NodeId),
    /// a shop leaves
    Leave(NodeId),
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Change::Join(s) => write!(f, "{s} joins as a learner"),
            Change::Promote(s) => write!(f, "{s} becomes a voter"),
            Change::Leave(s) => write!(f, "{s} leaves"),
        }
    }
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
    /// the answer to a PreVote: granted, for the term it asked about;
    /// refused, with the refuser's own term (chapter 8; before, the
    /// asked term, which left the PreVote gap)
    PreVoteReply { term: Term, granted: bool },
    /// [P] Fig. 2: the leader's lines for one shop. `prev_log_index` and
    /// `prev_log_term` name the line just before `entries`; with no
    /// entries it is a heartbeat. Chapter 7: `round` is the leader's
    /// latest round of read checks (ReadIndex), 0 before the first
    AppendEntries {
        term: Term,
        prev_log_index: Index,
        prev_log_term: Term,
        entries: Vec<Entry>,
        leader_commit: Index,
        round: u64,
    },
    /// the answer, with the shop's own term. Accepted: the shop's ledger
    /// matches the leader's up to `match_index`. Refused: it may match
    /// up to `match_index` at most, so the leader tries from the line after.
    /// Chapter 7: `round` is the AppendEntries' round, sent back
    AppendReply {
        term: Term,
        success: bool,
        match_index: Index,
        round: u64,
    },
    /// a customer's request (`read`, `write`, `cas`) or its answer, in
    /// Maelstrom's `lin-kv` words (chapter 3's naive store's messages)
    Kv(Kv),
    /// a follower passes a customer's request on to the leader
    Forward { client: NodeId, req: Kv },
    /// the leader passes the answer back to the shop the customer is at
    Answer { client: NodeId, reply: Kv },
    /// chapter 6, [P] Fig. 13: the leader's stock-take sheet for a shop
    /// that needs lines it has thrown away: the store as of line
    /// `last_included_index` (from `last_included_term`), and the shops
    /// as of that line. Sent whole, never in pieces
    InstallSnapshot {
        term: Term,
        last_included_index: Index,
        last_included_term: Term,
        store: BTreeMap<i64, i64>,
        shops: Shops,
    },
    /// chapter 6: a change to the shops, asked of the leader
    Change(Change),
    /// the leader's answer: done once the line is committed, or refused
    ChangeReply { done: bool, says: String },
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
        write!(f, "t{}", self.term)?;
        if let Some(shops) = &self.shops {
            write!(f, " (shops {shops})")?;
        }
        Ok(())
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
            Msg::PreVoteReply { term, granted } => match granted {
                true => write!(f, "pre-vote granted for term {term}"),
                // chapter 8: a refusal carries the refuser's own term
                false => write!(f, "pre-vote refused, term {term}"),
            },
            Msg::AppendEntries {
                term,
                prev_log_index,
                prev_log_term,
                entries,
                leader_commit,
                round,
            } => {
                let lines: Vec<String> =
                    entries.iter().map(|e| e.to_string()).collect();
                write!(
                    f,
                    "AppendEntries term {term}, prev_log_index \
                     {prev_log_index}, prev_log_term {prev_log_term}, \
                     entries [{}], leader_commit {leader_commit}",
                    lines.join(" ")
                )?;
                match round {
                    0 => Ok(()),
                    r => write!(f, ", round {r}"),
                }
            }
            Msg::AppendReply {
                term,
                success,
                match_index,
                round,
            } => {
                let how = if *success { "accepted" } else { "refused" };
                write!(
                    f,
                    "append {how}, term {term}, match_index {match_index}"
                )?;
                match round {
                    0 => Ok(()),
                    r => write!(f, ", round {r}"),
                }
            }
            Msg::Kv(m) => write!(f, "{m}"),
            Msg::Forward { client, req } => {
                write!(f, "for {client}: {req}")
            }
            Msg::Answer { client, reply } => {
                write!(f, "answer for {client}: {reply}")
            }
            Msg::InstallSnapshot {
                term,
                last_included_index,
                last_included_term,
                store,
                shops,
            } => write!(
                f,
                "InstallSnapshot term {term}, last_included_index \
                 {last_included_index}, last_included_term \
                 {last_included_term}, {} key(s), shops {shops}",
                store.len()
            ),
            Msg::Change(c) => write!(f, "change: {c}"),
            Msg::ChangeReply { done, says } => match done {
                true => write!(f, "done: {says}"),
                false => write!(f, "refused: {says}"),
            },
        }
    }
}

/// Chapter 7: the read round, 0 if the message carries none (a node
/// from an earlier chapter sends none).
fn round(body: &Json) -> Result<u64, String> {
    match body.get("round") {
        None => Ok(0),
        Some(_) => num(body, "round"),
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
                round: round(body)?,
            },
            "append_reply" => Msg::AppendReply {
                term: num(body, "term")?,
                success: yes(body, "success")?,
                match_index: num(body, "match_index")?,
                round: round(body)?,
            },
            "forward" => Msg::Forward {
                client: name(body, "client")?,
                req: Kv::from_json(inner(body, "req")?)?,
            },
            "answer" => Msg::Answer {
                client: name(body, "client")?,
                reply: Kv::from_json(inner(body, "reply")?)?,
            },
            "install_snapshot" => Msg::InstallSnapshot {
                term: num(body, "term")?,
                last_included_index: num(body, "last_included_index")?,
                last_included_term: num(body, "last_included_term")?,
                store: store_from(inner(body, "store")?)?,
                shops: shops_from(inner(body, "shops")?)?,
            },
            "change" => {
                let shop = name(body, "shop")?;
                Msg::Change(match body.get("what").and_then(Json::as_str) {
                    Some("join") => Change::Join(shop),
                    Some("promote") => Change::Promote(shop),
                    Some("leave") => Change::Leave(shop),
                    _ => return Err("no change \"what\"".into()),
                })
            }
            "change_reply" => Msg::ChangeReply {
                done: yes(body, "done")?,
                says: name(body, "says")?,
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
                round,
            } => {
                let mut v = vec![
                    ("type", Json::str("append_entries")),
                    ("term", n(term)),
                    ("prev_log_index", n(prev_log_index)),
                    ("prev_log_term", n(prev_log_term)),
                    ("entries", Json::Arr(entries.iter().map(line).collect())),
                    ("leader_commit", n(leader_commit)),
                ];
                if *round > 0 {
                    v.push(("round", n(round)));
                }
                v
            }
            Msg::AppendReply {
                term,
                success,
                match_index,
                round,
            } => {
                let mut v = vec![
                    ("type", Json::str("append_reply")),
                    ("term", n(term)),
                    ("success", Json::Bool(*success)),
                    ("match_index", n(match_index)),
                ];
                if *round > 0 {
                    v.push(("round", n(round)));
                }
                v
            }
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
            Msg::InstallSnapshot {
                term,
                last_included_index,
                last_included_term,
                store,
                shops,
            } => vec![
                ("type", Json::str("install_snapshot")),
                ("term", n(term)),
                ("last_included_index", n(last_included_index)),
                ("last_included_term", n(last_included_term)),
                ("store", store_json(store)),
                ("shops", shops_json(shops)),
            ],
            Msg::Change(c) => {
                let (what, shop) = match c {
                    Change::Join(s) => ("join", s),
                    Change::Promote(s) => ("promote", s),
                    Change::Leave(s) => ("leave", s),
                };
                vec![
                    ("type", Json::str("change")),
                    ("what", Json::str(what)),
                    ("shop", Json::str(shop)),
                ]
            }
            Msg::ChangeReply { done, says } => vec![
                ("type", Json::str("change_reply")),
                ("done", Json::Bool(*done)),
                ("says", Json::str(says)),
            ],
        };
        Json::obj(pairs)
    }
}

/// A ledger line as JSON: `{"term":4}` for a blank line, the customer's
/// request with who asked and where, or (chapter 6) the shops.
pub(crate) fn line(e: &Entry) -> Json {
    let mut pairs = vec![("term", Json::Int(e.term as i64))];
    if let Some(c) = &e.cmd {
        pairs.push(("client", Json::str(&c.client)));
        pairs.push(("at", Json::str(&c.at)));
        pairs.push(("req", c.req.to_json()));
    }
    if let Some(s) = &e.shops {
        pairs.push(("shops", shops_json(s)));
    }
    Json::obj(pairs)
}

/// One ledger line from its JSON, or why not.
pub(crate) fn entry(e: &Json) -> Result<Entry, String> {
    let cmd = match e.get("req") {
        None => None,
        Some(req) => Some(Cmd {
            client: name(e, "client")?,
            at: name(e, "at")?,
            req: Kv::from_json(req)?,
        }),
    };
    let shops = match e.get("shops") {
        None => None,
        Some(s) => Some(shops_from(s)?),
    };
    Ok(Entry {
        term: num(e, "term")?,
        cmd,
        shops,
    })
}

fn entries(body: &Json) -> Result<Vec<Entry>, String> {
    let list = body.get("entries").and_then(Json::as_arr);
    let list = list.ok_or("no list \"entries\"")?;
    list.iter().map(entry).collect()
}

/// `{"voters":["ruth","tom"],"learners":["jess"]}`
pub(crate) fn shops_json(s: &Shops) -> Json {
    let names =
        |v: &[NodeId]| Json::Arr(v.iter().map(|n| Json::str(n)).collect());
    Json::obj(vec![
        ("voters", names(&s.voters)),
        ("learners", names(&s.learners)),
    ])
}

pub(crate) fn shops_from(j: &Json) -> Result<Shops, String> {
    let names = |key: &str| -> Result<Vec<NodeId>, String> {
        let list = j.get(key).and_then(Json::as_arr);
        let list = list.ok_or_else(|| format!("no list {key:?}"))?;
        list.iter()
            .map(|n| n.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("{key:?}: not a list of names"))
    };
    Ok(Shops {
        voters: names("voters")?,
        learners: names("learners")?,
    })
}

/// The store as `[[key,value],...]`, keys in order.
pub(crate) fn store_json(store: &BTreeMap<i64, i64>) -> Json {
    let pair =
        |(k, v): (&i64, &i64)| Json::Arr(vec![Json::Int(*k), Json::Int(*v)]);
    Json::Arr(store.iter().map(pair).collect())
}

pub(crate) fn store_from(j: &Json) -> Result<BTreeMap<i64, i64>, String> {
    let list = j.as_arr().ok_or("the store is not a list")?;
    let mut out = BTreeMap::new();
    for p in list {
        match p.as_arr() {
            Some([k, v]) => match (k.as_i64(), v.as_i64()) {
                (Some(k), Some(v)) => {
                    out.insert(k, v);
                }
                _ => return Err("a store pair is not two numbers".into()),
            },
            _ => return Err("a store item is not a [key, value] pair".into()),
        }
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
                    Entry::blank(2),
                    Entry {
                        term: 4,
                        shops: None,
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
                round: 0,
            },
            Msg::AppendReply {
                term: 4,
                success: false,
                match_index: 1,
                round: 7,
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
            Msg::AppendEntries {
                term: 3,
                prev_log_index: 0,
                prev_log_term: 0,
                entries: vec![Entry {
                    term: 3,
                    cmd: None,
                    shops: Some(Shops {
                        voters: vec!["ruth".into(), "tom".into()],
                        learners: vec!["jess".into()],
                    }),
                }],
                leader_commit: 0,
                round: 3,
            },
            Msg::InstallSnapshot {
                term: 2,
                last_included_index: 40,
                last_included_term: 1,
                store: BTreeMap::from([(1, 5), (2, -3)]),
                shops: Shops::of(&["ruth".into(), "alan".into()]),
            },
            Msg::Change(Change::Join("jess".into())),
            Msg::Change(Change::Promote("jess".into())),
            Msg::Change(Change::Leave("tom".into())),
            Msg::ChangeReply {
                done: false,
                says: "no line of term 2 is committed yet".into(),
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
            r#"{"type":"install_snapshot","term":1,"last_included_index":2,"last_included_term":1,"store":[[1]],"shops":{"voters":[],"learners":[]}}"#,
            r#"{"type":"change","what":"swap","shop":"jess"}"#,
            r#"{"type":"append_entries","term":1,"prev_log_index":0,"prev_log_term":0,"entries":[{"term":1,"shops":{"voters":[3]}}],"leader_commit":0}"#,
        ] {
            assert!(
                Msg::from_json(&Json::parse(bad).unwrap()).is_err(),
                "{bad}"
            );
        }
    }
}
