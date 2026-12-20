//! Chapter 3: a key-value store with no agreement at all, built to fail.
//!
//! Each shop answers every read, write and compare-and-set from its own
//! copy at once, then sends the new value to the other shops and does not
//! wait for them (Maelstrom's `lin-kv` workload: `read`, `write`, `cas`).
//! A copy that receives a value takes it. On one shop this is a correct
//! store; on three shops it is correct only while every copy arrives
//! before the next request. Maelstrom's checker fails it once the network
//! is cut into two sides.

use std::collections::BTreeMap;
use std::fmt;

use crate::json::Json;
use crate::maelstrom::{Wire, int, kind};
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// Maelstrom's error codes for `lin-kv`.
pub(crate) const NOT_FOUND: i64 = 20;
pub(crate) const PRECONDITION: i64 = 22;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Read {
        id: i64,
        key: i64,
    },
    ReadOk {
        in_reply_to: i64,
        value: i64,
    },
    Write {
        id: i64,
        key: i64,
        value: i64,
    },
    WriteOk {
        in_reply_to: i64,
    },
    /// compare-and-set: set `key` to `to` only if it is now `from`
    Cas {
        id: i64,
        key: i64,
        from: i64,
        to: i64,
    },
    CasOk {
        in_reply_to: i64,
    },
    Error {
        in_reply_to: i64,
        code: i64,
        text: String,
    },
    /// shop to shop: my copy of `key` is now `value`
    Copy {
        key: i64,
        value: i64,
    },
}

impl fmt::Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Msg::Read { key, .. } => write!(f, "read key {key}"),
            Msg::ReadOk { value, .. } => write!(f, "it is {value}"),
            Msg::Write { key, value, .. } => {
                write!(f, "write key {key} = {value}")
            }
            Msg::WriteOk { .. } => write!(f, "written"),
            Msg::Cas { key, from, to, .. } => {
                write!(f, "set key {key} to {to} if it is {from}")
            }
            Msg::CasOk { .. } => write!(f, "done"),
            Msg::Error { code, text, .. } => write!(f, "error {code}: {text}"),
            Msg::Copy { key, value } => write!(f, "copy: key {key} = {value}"),
        }
    }
}

impl Wire for Msg {
    fn from_json(body: &Json) -> Result<Msg, String> {
        let id = || int(body, "msg_id");
        let key = || int(body, "key");
        let msg = match kind(body)? {
            "read" => Msg::Read {
                id: id()?,
                key: key()?,
            },
            "write" => Msg::Write {
                id: id()?,
                key: key()?,
                value: int(body, "value")?,
            },
            "cas" => Msg::Cas {
                id: id()?,
                key: key()?,
                from: int(body, "from")?,
                to: int(body, "to")?,
            },
            "copy" => Msg::Copy {
                key: key()?,
                value: int(body, "value")?,
            },
            // the answers, which chapter 5's shops pass to each other
            "read_ok" => Msg::ReadOk {
                in_reply_to: int(body, "in_reply_to")?,
                value: int(body, "value")?,
            },
            "write_ok" => Msg::WriteOk {
                in_reply_to: int(body, "in_reply_to")?,
            },
            "cas_ok" => Msg::CasOk {
                in_reply_to: int(body, "in_reply_to")?,
            },
            "error" => Msg::Error {
                in_reply_to: int(body, "in_reply_to")?,
                code: int(body, "code")?,
                text: match body.get("text").and_then(Json::as_str) {
                    Some(t) => t.to_string(),
                    None => String::new(),
                },
            },
            other => return Err(format!("unknown type {other:?}")),
        };
        Ok(msg)
    }

    fn to_json(&self) -> Json {
        let n = |v: &i64| Json::Int(*v);
        let pairs = match self {
            Msg::Read { id, key } => vec![
                ("type", Json::str("read")),
                ("msg_id", n(id)),
                ("key", n(key)),
            ],
            Msg::ReadOk { in_reply_to, value } => vec![
                ("type", Json::str("read_ok")),
                ("in_reply_to", n(in_reply_to)),
                ("value", n(value)),
            ],
            Msg::Write { id, key, value } => vec![
                ("type", Json::str("write")),
                ("msg_id", n(id)),
                ("key", n(key)),
                ("value", n(value)),
            ],
            Msg::WriteOk { in_reply_to } => vec![
                ("type", Json::str("write_ok")),
                ("in_reply_to", n(in_reply_to)),
            ],
            Msg::Cas { id, key, from, to } => vec![
                ("type", Json::str("cas")),
                ("msg_id", n(id)),
                ("key", n(key)),
                ("from", n(from)),
                ("to", n(to)),
            ],
            Msg::CasOk { in_reply_to } => vec![
                ("type", Json::str("cas_ok")),
                ("in_reply_to", n(in_reply_to)),
            ],
            Msg::Error {
                in_reply_to,
                code,
                text,
            } => vec![
                ("type", Json::str("error")),
                ("in_reply_to", n(in_reply_to)),
                ("code", n(code)),
                ("text", Json::str(text)),
            ],
            Msg::Copy { key, value } => vec![
                ("type", Json::str("copy")),
                ("key", n(key)),
                ("value", n(value)),
            ],
        };
        Json::obj(pairs)
    }
}

/// One shop's store: its own copy of every key.
pub struct NaiveStore {
    peers: Vec<NodeId>,
    copy: BTreeMap<i64, i64>,
}

impl NaiveStore {
    pub fn new(me: &str, all: &[NodeId]) -> NaiveStore {
        NaiveStore {
            peers: all.iter().filter(|n| *n != me).cloned().collect(),
            copy: BTreeMap::new(),
        }
    }

    /// This shop's copy of `key`.
    pub fn get(&self, key: i64) -> Option<i64> {
        self.copy.get(&key).copied()
    }

    /// Set `key` here, and tell every other shop without waiting.
    fn set(&mut self, key: i64, value: i64) -> Vec<Effect<Msg>> {
        self.copy.insert(key, value);
        let copy = Msg::Copy { key, value };
        let to = self.peers.iter().cloned();
        to.map(|to| Effect::Send {
            to,
            msg: copy.clone(),
        })
        .collect()
    }
}

pub(crate) fn error(in_reply_to: i64, code: i64, text: &str) -> Msg {
    let text = text.to_string();
    Msg::Error {
        in_reply_to,
        code,
        text,
    }
}

impl Node for NaiveStore {
    type Msg = Msg;

    fn handle(&mut self, _now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let Input::Message { from, msg } = input else {
            return vec![];
        };
        let mut out = Vec::new();
        let reply = match msg {
            Msg::Read { id, key } => match self.get(key) {
                Some(value) => Msg::ReadOk {
                    in_reply_to: id,
                    value,
                },
                None => error(id, NOT_FOUND, "no such key"),
            },
            Msg::Write { id, key, value } => {
                out = self.set(key, value);
                Msg::WriteOk { in_reply_to: id }
            }
            Msg::Cas {
                id,
                key,
                from: was,
                to,
            } => match self.get(key) {
                None => error(id, NOT_FOUND, "no such key"),
                Some(now) if now != was => {
                    error(id, PRECONDITION, &format!("it is {now}, not {was}"))
                }
                Some(_) => {
                    out = self.set(key, to);
                    Msg::CasOk { in_reply_to: id }
                }
            },
            Msg::Copy { key, value } => {
                // no stamp, no check: the last copy to arrive wins
                self.copy.insert(key, value);
                return vec![];
            }
            _ => return vec![],
        };
        // the customer is answered first; the copies follow
        out.insert(
            0,
            Effect::Send {
                to: from,
                msg: reply,
            },
        );
        out
    }

    fn status(&self) -> String {
        let keys: Vec<String> = self
            .copy
            .iter()
            .map(|(k, v)| format!("key {k} = {v}"))
            .collect();
        keys.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shops() -> Vec<NodeId> {
        ["ruth", "tom", "alan"].map(String::from).to_vec()
    }

    fn ask(s: &mut NaiveStore, msg: Msg) -> Vec<Effect<Msg>> {
        s.handle(
            0,
            Input::Message {
                from: "c1".into(),
                msg,
            },
        )
    }

    #[test]
    fn answers_from_its_own_copy_and_copies_without_waiting() {
        let mut ruth = NaiveStore::new("ruth", &shops());
        let out = ask(
            &mut ruth,
            Msg::Write {
                id: 1,
                key: 1,
                value: 5,
            },
        );
        // the answer, then one copy to each other shop
        assert_eq!(out.len(), 3);
        let cas = Msg::Cas {
            id: 2,
            key: 1,
            from: 4,
            to: 3,
        };
        let out = ask(&mut ruth, cas);
        assert_eq!(
            out,
            vec![Effect::Send {
                to: "c1".into(),
                msg: error(2, PRECONDITION, "it is 5, not 4"),
            }]
        );
        let read = ask(&mut ruth, Msg::Read { id: 3, key: 9 });
        assert!(matches!(
            &read[0],
            Effect::Send {
                msg: Msg::Error { code: 20, .. },
                ..
            }
        ));
    }

    #[test]
    fn lin_kv_bodies() {
        let cas = r#"{"type":"cas","key":0,"from":2,"to":3,"msg_id":8}"#;
        let msg = Msg::from_json(&Json::parse(cas).unwrap()).unwrap();
        assert_eq!(
            msg,
            Msg::Cas {
                id: 8,
                key: 0,
                from: 2,
                to: 3
            }
        );
        let err = error(8, PRECONDITION, "it is 1, not 2").to_json();
        assert_eq!(
            err.to_string(),
            r#"{"code":22,"in_reply_to":8,"text":"it is 1, not 2","type":"error"}"#
        );
        let key_as_text = r#"{"type":"read","key":"a","msg_id":1}"#;
        assert!(Msg::from_json(&Json::parse(key_as_text).unwrap()).is_err());
    }
}
