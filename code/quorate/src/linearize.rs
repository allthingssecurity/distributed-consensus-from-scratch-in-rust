//! Chapter 7: a linearizability checker, from scratch.
//!
//! A history is what the customers saw: each operation's call, its answer
//! (or none, if no answer came), and the order those happened in. The
//! history is linearizable (Herlihy and Wing, 1990) if some order of the
//! operations, one at a time, gives every answer a customer was given,
//! and puts an operation that finished before another started before it.
//!
//! The search is Wing and Gong's (1993), as Lowe describes it ("Testing
//! for Linearizability", 2017, §3): take the operations whose call comes
//! before every answer still in the history (any of them could have taken
//! effect first); try one against a model of one register; if the model
//! gives the same answer, take the operation out of the history and go
//! on; if nothing fits, put the last one back and try the next. Lowe's
//! change (§3.1) is a cache: a set of the configurations already tried,
//! each the operations placed so far and the register's value. Two orders
//! that reach the same configuration need only be searched once. Without
//! it (`tree`), the search is Wing and Gong's own.
//!
//! A store of many keys is many registers: linearizability is local
//! (Herlihy and Wing, §3.3), so the checker splits the history by key and
//! checks each key's operations on their own, as Knossos does for
//! Maelstrom's lin-kv.

use std::collections::{BTreeMap, BTreeSet};

/// What the customer asked of one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Read,
    Write(i64),
    /// set it to `.1` if it is `.0`
    Cas(i64, i64),
}

/// What the customer was told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    /// a read's answer: the value, or None for "no such key"
    Value(Option<i64>),
    /// a write or a compare-and-set that was done
    Done,
    /// a compare-and-set refused: the key did not hold `from`
    NotDone,
    /// no answer came: it may have taken effect, at any time after its call
    Nothing,
}

/// One operation in a history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Op {
    pub key: i64,
    pub call: Call,
    pub told: Told,
    /// the place of its call in the history's order
    pub start: usize,
    /// the place of its answer; None: no answer
    pub end: Option<usize>,
    /// how to name it in a verdict
    pub label: String,
}

/// The model: one register, None before the first write. The value it
/// holds after `op`, if `op`'s answer fits a register holding `now`.
pub fn step(now: Option<i64>, op: &Op) -> Option<Option<i64>> {
    match (op.call, op.told) {
        (Call::Read, Told::Value(v)) => (now == v).then_some(now),
        (Call::Read, _) => Some(now),
        (Call::Write(v), Told::Done | Told::Nothing) => Some(Some(v)),
        (Call::Cas(from, to), Told::Done) => {
            (now == Some(from)).then_some(Some(to))
        }
        (Call::Cas(from, _), Told::NotDone) => {
            (now != Some(from)).then_some(now)
        }
        (Call::Cas(from, to), Told::Nothing) => match now == Some(from) {
            true => Some(Some(to)),
            false => Some(now),
        },
        _ => None,
    }
}

/// One key's verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub linearizable: bool,
    /// the operations checked
    pub ops: usize,
    /// how many times the model was asked to take an operation
    pub steps: u64,
    /// not linearizable: the most operations any order placed, and the
    /// operation nothing explained after them
    pub placed: usize,
    pub stuck: Option<String>,
    /// the search stopped at its limit of steps, with no verdict
    pub gave_up: bool,
}

/// The events of one key's history in order: (place, operation, is it
/// the call). An operation with no answer has its answer after all others.
fn events(ops: &[Op]) -> Vec<(usize, usize, bool)> {
    let mut ev = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        ev.push((op.start, i, true));
        ev.push((op.end.unwrap_or(usize::MAX), i, false));
    }
    ev.sort();
    ev
}

/// Wing and Gong's search over one register's history; with `cache`,
/// Lowe's set of configurations already tried. After `most` steps it
/// gives up.
pub fn check_register(ops: &[Op], cache: bool, most: u64) -> Verdict {
    let ev = events(ops);
    let n = ev.len();
    // a doubly linked list of the events still in the history; slot n is
    // its head, before the first event and after the last
    let mut next: Vec<usize> = (0..=n).map(|k| (k + 1) % (n + 1)).collect();
    let mut prev: Vec<usize> = (0..=n).map(|k| (k + n) % (n + 1)).collect();
    // each operation's answer, as a place in `ev`
    let mut ret_at = vec![0; ops.len()];
    for (k, &(_, i, is_call)) in ev.iter().enumerate() {
        if !is_call {
            ret_at[i] = k;
        }
    }
    let unlink = |next: &mut Vec<usize>, prev: &mut Vec<usize>, k: usize| {
        let (p, q) = (prev[k], next[k]);
        next[p] = q;
        prev[q] = p;
    };
    let relink = |next: &mut Vec<usize>, prev: &mut Vec<usize>, k: usize| {
        let (p, q) = (prev[k], next[k]);
        next[p] = k;
        prev[q] = k;
    };
    let words = ops.len().div_ceil(64);
    let mut placed = vec![0u64; words];
    let mut seen: BTreeSet<(Vec<u64>, Option<i64>)> = BTreeSet::new();
    // (the call event taken, the register's value before it)
    let mut stack: Vec<(usize, Option<i64>)> = Vec::new();
    let mut value: Option<i64> = None;
    let mut steps = 0u64;
    let mut best = (0usize, None::<usize>);
    let mut at = next[n];
    loop {
        if next[n] == n {
            return Verdict {
                linearizable: true,
                ops: ops.len(),
                steps,
                placed: ops.len(),
                stuck: None,
                gave_up: false,
            };
        }
        if steps >= most {
            return Verdict {
                linearizable: false,
                ops: ops.len(),
                steps,
                placed: best.0,
                stuck: None,
                gave_up: true,
            };
        }
        let (_, i, is_call) = ev[at];
        if is_call {
            steps += 1;
            if let Some(after) = step(value, &ops[i]) {
                placed[i / 64] |= 1 << (i % 64);
                if !cache || seen.insert((placed.clone(), after)) {
                    stack.push((at, value));
                    value = after;
                    unlink(&mut next, &mut prev, at);
                    unlink(&mut next, &mut prev, ret_at[i]);
                    at = next[n];
                    continue;
                }
                placed[i / 64] &= !(1 << (i % 64));
            }
            at = next[at];
            continue;
        }
        // an answer: every operation that could come first has been tried
        if stack.len() >= best.0 {
            best = (stack.len(), Some(i));
        }
        let Some((c, before)) = stack.pop() else {
            return Verdict {
                linearizable: false,
                ops: ops.len(),
                steps,
                placed: best.0,
                stuck: best.1.map(|j| ops[j].label.clone()),
                gave_up: false,
            };
        };
        let j = ev[c].1;
        relink(&mut next, &mut prev, ret_at[j]);
        relink(&mut next, &mut prev, c);
        placed[j / 64] &= !(1 << (j % 64));
        value = before;
        at = next[c];
    }
}

/// A key-value history, checked one key at a time: each key's verdict.
pub fn check_map(ops: &[Op], cache: bool, most: u64) -> BTreeMap<i64, Verdict> {
    let mut by_key: BTreeMap<i64, Vec<Op>> = BTreeMap::new();
    for op in ops {
        by_key.entry(op.key).or_default().push(op.clone());
    }
    by_key
        .into_iter()
        .map(|(k, ops)| (k, check_register(&ops, cache, most)))
        .collect()
}

/// The verdict as lines: one per key, then the whole history's.
pub fn report(ops: &[Op], cache: bool, most: u64) -> Vec<String> {
    let unanswered = ops.iter().filter(|o| o.end.is_none()).count();
    let verdicts = check_map(ops, cache, most);
    let mut out = vec![format!(
        "history: {} operations ({unanswered} never answered) on {} key(s)",
        ops.len(),
        verdicts.len()
    )];
    let mut bad = 0;
    let mut unsure = 0;
    for (k, v) in &verdicts {
        if v.gave_up {
            unsure += 1;
            out.push(format!(
                "key {k}: gave up after {} steps: {} operations, at most {} \
                 placed",
                v.steps, v.ops, v.placed
            ));
            continue;
        }
        if v.linearizable {
            out.push(format!(
                "key {k}: linearizable: {} operations, {} steps",
                v.ops, v.steps
            ));
            continue;
        }
        bad += 1;
        out.push(format!(
            "key {k}: not linearizable: {} operations, {} steps; the \
             longest order places {}, then nothing explains {}",
            v.ops,
            v.steps,
            v.placed,
            v.stuck.clone().unwrap_or_default()
        ));
    }
    out.push(match (bad, unsure) {
        (0, 0) => "verdict: linearizable".to_string(),
        (0, u) => format!("verdict: none ({u} key(s) not finished)"),
        (n, _) => format!(
            "verdict: not linearizable ({n} of {} keys)",
            verdicts.len()
        ),
    });
    out
}

// ---- histories from the simulator ----

use crate::naive::Msg as Kv;
use crate::sim::{Said, secs};

/// The operations in the simulator's counter log (`Sim::counter`), for
/// any node whose messages hold `lin-kv` requests and answers. `kv` finds
/// the request or answer in a node's message. An answer of error 11 says
/// nothing was done: that operation is left out, as Maelstrom leaves out
/// a request that failed.
pub fn from_counter<M>(
    said: &[Said<M>],
    kv: impl Fn(&M) -> Option<&Kv>,
) -> Vec<Op> {
    let mut ops: Vec<Op> = Vec::new();
    // (shop, request number) -> the operation: two shops' customers may
    // use the same numbers, and an answer is given at the customer's shop
    let mut open: BTreeMap<(String, i64), usize> = BTreeMap::new();
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    for (place, s) in said.iter().enumerate() {
        let Some(m) = kv(&s.msg) else { continue };
        if s.asked {
            let (id, key, call) = match *m {
                Kv::Read { id, key } => (id, key, Call::Read),
                Kv::Write { id, key, value } => (id, key, Call::Write(value)),
                Kv::Cas { id, key, from, to } => (id, key, Call::Cas(from, to)),
                _ => continue,
            };
            open.insert((s.node.clone(), id), ops.len());
            ops.push(Op {
                key,
                call,
                told: Told::Nothing,
                start: place,
                end: None,
                label: format!(
                    "request {id} at {} (t={}): {m}",
                    s.node,
                    secs(s.at)
                ),
            });
            continue;
        }
        let (id, told) = match *m {
            Kv::ReadOk { in_reply_to, value } => {
                (in_reply_to, Told::Value(Some(value)))
            }
            Kv::WriteOk { in_reply_to } | Kv::CasOk { in_reply_to } => {
                (in_reply_to, Told::Done)
            }
            Kv::Error {
                in_reply_to, code, ..
            } => match code {
                crate::naive::NOT_FOUND => (in_reply_to, Told::Value(None)),
                crate::naive::PRECONDITION => (in_reply_to, Told::NotDone),
                _ => (in_reply_to, Told::Nothing),
            },
            _ => continue,
        };
        let Some(i) = open.remove(&(s.node.clone(), id)) else {
            continue;
        };
        let op = &mut ops[i];
        if let Kv::Error { code, .. } = *m
            && code != crate::naive::NOT_FOUND
            && code != crate::naive::PRECONDITION
        {
            gone.insert(i);
            continue;
        }
        // "no such key" for a compare-and-set: it was not done
        let told = match (op.call, told) {
            (Call::Cas(..), Told::Value(None)) => Told::NotDone,
            _ => told,
        };
        op.told = told;
        op.end = Some(place);
        let what = match told {
            Told::Value(Some(v)) => format!(", told {v}"),
            Told::Value(None) => ", told no such key".to_string(),
            Told::Done => ", done".to_string(),
            Told::NotDone => ", not done".to_string(),
            Told::Nothing => String::new(),
        };
        op.label += &format!("{what} (t={})", secs(s.at));
    }
    ops.into_iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, o)| o)
        // a read with no answer says nothing about the key
        .filter(|o| !(o.call == Call::Read && o.end.is_none()))
        .collect()
}

// ---- histories from Maelstrom ----

/// The operations in a Maelstrom lin-kv `history.txt`: one line per
/// event, `PROCESS<tab>:TYPE<tab>:F<tab>VALUE`, in the order they
/// happened. An `:ok` answers the process's open call; a `:fail` says it
/// was not done (left out, as Knossos leaves it out); an `:info` says no
/// one knows (the call stays open to the end). A read with no answer is
/// left out.
pub fn from_maelstrom(text: &str) -> Result<Vec<Op>, String> {
    let mut ops: Vec<Op> = Vec::new();
    let mut open: BTreeMap<String, usize> = BTreeMap::new();
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    for (n, line) in text.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 4 || !f[0].chars().all(|c| c.is_ascii_digit()) {
            continue; // the nemesis's lines, or a blank one
        }
        let (proc_, kind, func, value) = (f[0], f[1], f[2], f[3]);
        let nums = edn_numbers(value);
        let bad = || format!("history line {}: cannot read {value:?}", n + 1);
        let key = *nums.first().ok_or_else(bad)?;
        match kind {
            ":invoke" => {
                let call = match (func, &nums[..]) {
                    (":read", _) => Call::Read,
                    (":write", [_, v]) => Call::Write(*v),
                    (":cas", [_, a, b]) => Call::Cas(*a, *b),
                    _ => return Err(bad()),
                };
                open.insert(proc_.to_string(), ops.len());
                let what = match call {
                    Call::Read => format!("read key {key}"),
                    Call::Write(v) => format!("write key {key} = {v}"),
                    Call::Cas(a, b) => {
                        format!("set key {key} to {b} if it is {a}")
                    }
                };
                ops.push(Op {
                    key,
                    call,
                    told: Told::Nothing,
                    start: n,
                    end: None,
                    label: format!(
                        "process {proc_}'s {what} (history line {})",
                        n + 1
                    ),
                });
            }
            ":ok" | ":fail" | ":info" => {
                let Some(i) = open.remove(proc_) else {
                    return Err(format!(
                        "history line {}: process {proc_} has no call open",
                        n + 1
                    ));
                };
                match kind {
                    ":fail" => {
                        gone.insert(i);
                    }
                    ":ok" => {
                        let op = &mut ops[i];
                        op.end = Some(n);
                        op.told = match op.call {
                            Call::Read => Told::Value(nums.get(1).copied()),
                            _ => Told::Done,
                        };
                        if let Told::Value(v) = op.told {
                            let v = v.map_or("nil".into(), |v| v.to_string());
                            op.label += &format!(", told {v}");
                        }
                    }
                    _ => {} // :info: may have been done, at any time
                }
            }
            _ => return Err(format!("history line {}: no type {kind}", n + 1)),
        }
    }
    Ok(ops
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, o)| o)
        .filter(|o| !(o.call == Call::Read && o.end.is_none()))
        .collect())
}

/// The whole numbers in an edn value, in order: `[0 [2 3]]` is 0, 2, 3;
/// `[1 nil]` is 1 (a read's call, or a read of a key with no value).
fn edn_numbers(text: &str) -> Vec<i64> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '-'))
        .filter_map(|w| w.parse().ok())
        .collect()
}

/// `quorate lincheck HISTORY [--tree] [--most STEPS]`: check a Maelstrom
/// lin-kv history.txt, one key at a time. `--tree`: without Lowe's
/// cache; `--most`: give up on a key after that many steps.
pub fn main(args: &[String]) -> Result<(), String> {
    let mut file = None;
    let mut cache = true;
    let mut most = u64::MAX;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--tree" => cache = false,
            "--most" => {
                let v = it.next().ok_or("--most needs a number")?;
                most = v.parse().map_err(|_| format!("{v:?}: not a number"))?;
            }
            f if !f.starts_with("--") && file.is_none() => file = Some(f),
            _ => return Err(format!("no option {a}")),
        }
    }
    let file = file.ok_or("name a Maelstrom history.txt")?;
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read the history: {e}"))?;
    let ops = from_maelstrom(&text)?;
    for line in report(&ops, cache, most) {
        println!("{line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(call: Call, told: Told, start: usize, end: Option<usize>) -> Op {
        Op {
            key: 1,
            call,
            told,
            start,
            end,
            label: format!("{call:?} {told:?}"),
        }
    }

    #[test]
    fn a_read_after_a_write_must_see_it() {
        // write 5 finishes, then a read starts: it must say 5
        let w = op(Call::Write(5), Told::Done, 0, Some(1));
        let good = op(Call::Read, Told::Value(Some(5)), 2, Some(3));
        let stale = op(Call::Read, Told::Value(None), 2, Some(3));
        assert!(
            check_register(&[w.clone(), good], true, u64::MAX).linearizable
        );
        let v = check_register(&[w, stale], true, u64::MAX);
        assert!(!v.linearizable);
        assert_eq!(v.placed, 1);
    }

    #[test]
    fn overlapping_operations_may_go_either_way() {
        // the read overlaps the write: before it or after it, both fit
        let w = op(Call::Write(5), Told::Done, 0, Some(3));
        for saw in [None, Some(5)] {
            let r = op(Call::Read, Told::Value(saw), 1, Some(2));
            assert!(
                check_register(&[w.clone(), r], true, u64::MAX).linearizable
            );
        }
    }

    #[test]
    fn a_write_never_answered_may_have_happened() {
        let w = op(Call::Write(7), Told::Nothing, 0, None);
        let r = op(Call::Read, Told::Value(Some(7)), 1, Some(2));
        let r2 = op(Call::Read, Told::Value(None), 3, Some(4));
        assert!(
            check_register(&[w.clone(), r.clone()], true, u64::MAX)
                .linearizable
        );
        // 7, then nothing: a write cannot be undone
        assert!(!check_register(&[w, r, r2], true, u64::MAX).linearizable);
    }

    #[test]
    fn the_cache_changes_the_steps_not_the_verdict() {
        // six reads at once, then a read nothing explains
        let mut ops = vec![op(Call::Write(1), Told::Done, 0, Some(1))];
        for k in 0..6 {
            ops.push(op(Call::Read, Told::Value(Some(1)), 2 + k, Some(20)));
        }
        ops.push(op(Call::Read, Told::Value(Some(9)), 30, Some(31)));
        let with = check_register(&ops, true, u64::MAX);
        let without = check_register(&ops, false, u64::MAX);
        assert!(check_register(&ops, false, 10).gave_up);
        assert!(!with.linearizable && !without.linearizable);
        assert!(with.steps < without.steps);
    }

    #[test]
    fn maelstrom_lines_become_operations() {
        let text = "0\t:invoke\t:write\t[0 3]\n\
                    1\t:invoke\t:read\t[0 nil]\n\
                    0\t:ok\t:write\t[0 3]\n\
                    1\t:ok\t:read\t[0 3]\n\
                    :nemesis\t:info\t:start-partition\tnil\n\
                    0\t:invoke\t:cas\t[0 [3 4]]\n\
                    0\t:fail\t:cas\t[0 [3 4]]\t[:precondition-failed x]\n\
                    1\t:invoke\t:read\t[0 nil]\n\
                    1\t:ok\t:read\t[0 2]\n";
        let ops = from_maelstrom(text).unwrap();
        assert_eq!(ops.len(), 3); // the failed cas is left out
        assert_eq!(ops[1].told, Told::Value(Some(3)));
        let v = check_map(&ops, true, u64::MAX);
        assert!(!v[&0].linearizable); // 2 was never written
        assert!(from_maelstrom("0\t:ok\t:read\t[0 1]\n").is_err());
    }
}
