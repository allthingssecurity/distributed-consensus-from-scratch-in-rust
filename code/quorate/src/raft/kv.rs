//! Chapter 5: the key-value store that the committed ledger lines build.
//!
//! Every shop keeps a copy of the store and changes it only by applying
//! committed lines, in order, line 1 first ([P] Fig. 2, All Servers:
//! "If commitIndex > lastApplied: increment lastApplied, apply
//! log[lastApplied] to state machine"). Since every shop applies the same
//! lines in the same order, every copy goes through the same values: a
//! replicated state machine ([P] §2). The requests and answers are
//! Maelstrom's `lin-kv` ones, chapter 3's naive store's messages.

use std::collections::BTreeMap;

pub use crate::naive::Msg as Kv;
use crate::naive::{NOT_FOUND, PRECONDITION, error};

/// Maelstrom's code for "definitely not done": no leader is known, so the
/// request was never written into any ledger (doc/protocol.md, code 11).
pub const TEMPORARILY_UNAVAILABLE: i64 = 11;

/// The request's id, for a customer's request; None for anything else.
pub fn request_id(req: &Kv) -> Option<i64> {
    match req {
        Kv::Read { id, .. } | Kv::Write { id, .. } | Kv::Cas { id, .. } => {
            Some(*id)
        }
        _ => None,
    }
}

/// The request an answer answers.
pub fn answers(reply: &Kv) -> Option<i64> {
    match reply {
        Kv::ReadOk { in_reply_to, .. }
        | Kv::WriteOk { in_reply_to }
        | Kv::CasOk { in_reply_to }
        | Kv::Error { in_reply_to, .. } => Some(*in_reply_to),
        _ => None,
    }
}

/// Apply one committed request to the store and say what to answer.
pub fn apply(store: &mut BTreeMap<i64, i64>, req: &Kv) -> Option<Kv> {
    let reply = match *req {
        Kv::Read { id, key } => match store.get(&key) {
            Some(&value) => Kv::ReadOk {
                in_reply_to: id,
                value,
            },
            None => error(id, NOT_FOUND, "no such key"),
        },
        Kv::Write { id, key, value } => {
            store.insert(key, value);
            Kv::WriteOk { in_reply_to: id }
        }
        Kv::Cas { id, key, from, to } => match store.get(&key).copied() {
            None => error(id, NOT_FOUND, "no such key"),
            Some(now) if now != from => {
                error(id, PRECONDITION, &format!("it is {now}, not {from}"))
            }
            Some(_) => {
                store.insert(key, to);
                Kv::CasOk { in_reply_to: id }
            }
        },
        _ => return None,
    };
    Some(reply)
}

/// The answer when no leader is known.
pub fn unavailable(id: i64) -> Kv {
    error(id, TEMPORARILY_UNAVAILABLE, "no leader known")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_lines_make_the_same_store() {
        let lines = [
            Kv::Write {
                id: 1,
                key: 0,
                value: 4,
            },
            Kv::Cas {
                id: 2,
                key: 0,
                from: 4,
                to: 2,
            },
            Kv::Cas {
                id: 3,
                key: 0,
                from: 4,
                to: 1,
            },
            Kv::Read { id: 4, key: 0 },
        ];
        let mut a = BTreeMap::new();
        let mut b = BTreeMap::new();
        let ra: Vec<_> = lines.iter().map(|l| apply(&mut a, l)).collect();
        let rb: Vec<_> = lines.iter().map(|l| apply(&mut b, l)).collect();
        assert_eq!(a, b);
        assert_eq!(ra, rb);
        assert_eq!(
            ra[3],
            Some(Kv::ReadOk {
                in_reply_to: 4,
                value: 2
            })
        );
        assert!(matches!(ra[2], Some(Kv::Error { code: 22, .. })));
    }
}
