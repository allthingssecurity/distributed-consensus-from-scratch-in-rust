//! Chapter 6: what a Raft shop puts on its disk, and reading it back.
//!
//! The file is a write-ahead log: plain text, one record a line, each
//! added (and synced) before the shop acts on it. A reader can open it:
//!
//!   term 2                       the current term is now 2
//!   vote ruth                    this term's vote went to ruth ("vote none": not yet)
//!   line 3 {"term":2}            ledger line 3, as AppendEntries carries it
//!   remove 3                     line 3 and every line after it are gone
//!   snapshot 40 1 {...}          the stock-take sheet: the store and the
//!                                shops as of line 40, from term 1; the
//!                                lines up to 40 are gone
//!
//! Reading the records in order gives back the term, the vote and the
//! ledger ([P] Fig. 2's persistent state) and the latest snapshot. A file
//! whose last record has no newline was cut short by a crash in the middle
//! of a write: that record was never synced, so nothing was answered on
//! it, and it is left out. Any other record that cannot be read stops the
//! restart: a shop that is unsure of its own ledger must not vote.

use std::collections::BTreeMap;

use super::{Entry, Index, Shops, Term};
use crate::json::Json;
use crate::node::NodeId;

/// The stock-take sheet ([P] §7): the store and the shops as of line
/// `index`, which was written in `term`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snap {
    pub index: Index,
    pub term: Term,
    pub store: BTreeMap<i64, i64>,
    /// the shops as of `index`; None before any snapshot
    pub shops: Option<Shops>,
}

/// What a disk gave back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub term: Term,
    pub vote: Option<NodeId>,
    pub snap: Snap,
    /// the lines after the snapshot's last line
    pub lines: Vec<Entry>,
    /// how many records were read
    pub records: usize,
    /// the last record was cut short, and left out
    pub torn: bool,
}

impl Saved {
    pub fn last_index(&self) -> Index {
        self.snap.index + self.lines.len() as Index
    }
}

pub fn term(t: Term) -> String {
    format!("term {t}")
}

pub fn vote(v: Option<&NodeId>) -> String {
    format!("vote {}", v.map_or("none", |v| v.as_str()))
}

pub fn line(index: Index, e: &Entry) -> String {
    format!("line {index} {}", super::line(e))
}

pub fn remove(from: Index) -> String {
    format!("remove {from}")
}

pub fn snapshot(s: &Snap) -> String {
    let mut pairs = vec![("store", super::store_json(&s.store))];
    if let Some(shops) = &s.shops {
        pairs.push(("shops", super::shops_json(shops)));
    }
    format!("snapshot {} {} {}", s.index, s.term, Json::obj(pairs))
}

fn number(n: usize, word: &str, v: Option<&str>) -> Result<u64, String> {
    v.and_then(|v| v.parse().ok())
        .ok_or_else(|| format!("record {n}: {word} without a number"))
}

/// Read a disk's text back, record by record.
pub fn read(text: &str) -> Result<Saved, String> {
    let mut saved = Saved::default();
    let whole = match text.rfind('\n') {
        Some(i) => &text[..=i],
        None => "",
    };
    saved.torn = whole.len() < text.len();
    for (k, record) in whole.lines().enumerate() {
        let n = k + 1;
        if record.is_empty() {
            continue;
        }
        saved.records += 1;
        let mut words = record.splitn(2, ' ');
        let word = words.next().unwrap_or("");
        let rest = words.next();
        match word {
            "term" => saved.term = number(n, word, rest)?,
            "vote" => {
                saved.vote = match rest {
                    Some("none") => None,
                    Some(v) if !v.is_empty() && !v.contains(' ') => {
                        Some(v.to_string())
                    }
                    _ => return Err(format!("record {n}: vote for whom?")),
                }
            }
            "line" => {
                let (i, json) = rest
                    .and_then(|r| r.split_once(' '))
                    .ok_or(format!("record {n}: line without a number"))?;
                let i = number(n, word, Some(i))?;
                let want = saved.last_index() + 1;
                if i != want {
                    return Err(format!(
                        "record {n}: line {i}, but the next line is {want}"
                    ));
                }
                let e = Json::parse(json)
                    .and_then(|j| super::entry(&j))
                    .map_err(|e| format!("record {n}: line {i}: {e}"))?;
                saved.lines.push(e);
            }
            "remove" => {
                let from = number(n, word, rest)?;
                if from <= saved.snap.index || from > saved.last_index() + 1 {
                    return Err(format!(
                        "record {n}: remove {from}, but the ledger holds lines \
                         {} to {}",
                        saved.snap.index + 1,
                        saved.last_index()
                    ));
                }
                saved.lines.truncate((from - saved.snap.index - 1) as usize);
            }
            "snapshot" => {
                let parts: Vec<&str> =
                    rest.unwrap_or("").splitn(3, ' ').collect();
                let [i, t, json] = parts[..] else {
                    return Err(format!("record {n}: snapshot needs 3 parts"));
                };
                let j = Json::parse(json)
                    .map_err(|e| format!("record {n}: snapshot: {e}"))?;
                let store = j
                    .get("store")
                    .ok_or("no store".to_string())
                    .and_then(super::store_from)
                    .map_err(|e| format!("record {n}: snapshot: {e}"))?;
                let shops =
                    match j.get("shops") {
                        None => None,
                        Some(s) => Some(super::shops_from(s).map_err(|e| {
                            format!("record {n}: snapshot: {e}")
                        })?),
                    };
                saved.snap = Snap {
                    index: number(n, word, Some(i))?,
                    term: number(n, word, Some(t))?,
                    store,
                    shops,
                };
                saved.lines.clear();
            }
            _ => return Err(format!("record {n}: cannot read {record:?}")),
        }
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_read_back_in_order() {
        let text = "term 1\nvote ruth\nline 1 {\"term\":1}\nline 2 {\"term\":1}\n\
                    term 2\nvote none\nremove 2\nline 2 {\"term\":2}\n";
        let s = read(text).unwrap();
        assert_eq!(s.term, 2);
        assert_eq!(s.vote, None);
        assert_eq!(s.lines, vec![Entry::blank(1), Entry::blank(2)]);
        assert_eq!(s.records, 8);
        assert!(!s.torn);
    }

    #[test]
    fn a_snapshot_starts_the_ledger_after_its_line() {
        let snap = Snap {
            index: 40,
            term: 1,
            store: BTreeMap::from([(1, 5)]),
            shops: Some(Shops::of(&["ruth".into(), "tom".into()])),
        };
        let text = format!(
            "{}\n{}\n{}\n{}\n",
            snapshot(&snap),
            term(2),
            vote(Some(&"tom".into())),
            line(41, &Entry::blank(2))
        );
        let s = read(&text).unwrap();
        assert_eq!(s.snap, snap);
        assert_eq!(s.last_index(), 41);
        assert_eq!(s.vote.as_deref(), Some("tom"));
    }

    #[test]
    fn a_torn_last_record_is_left_out() {
        let s = read("term 3\nvote alan\nline 1 {\"te").unwrap();
        assert!(s.torn);
        assert_eq!((s.term, s.lines.len()), (3, 0));
    }

    #[test]
    fn a_bad_record_is_refused_not_a_panic() {
        for bad in [
            "term three\n",
            "vote\n",
            "line 2 {\"term\":1}\n",
            "line 1 {\"term\":-1}\n",
            "remove 5\n",
            "snapshot 4 1\n",
            "shelf 2\n",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
