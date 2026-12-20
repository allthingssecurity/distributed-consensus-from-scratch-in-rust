//! Chapter 3: the Maelstrom adapter, the book's second driver.
//!
//! Maelstrom starts one copy of a node program for each node and talks to
//! it on its standard input and output, one JSON message per line:
//!
//!   {"src":"c1","dest":"n0","body":{"type":"read","msg_id":3}}
//!
//! The adapter reads a line, turns its body into the node's own message
//! (the `Wire` trait), hands it to the node as an `Input`, and writes every
//! `Send` the node returns back out as a line. It keeps the node's timers on
//! the computer's clock. The node's notes go to standard error, which
//! Maelstrom keeps in the run's node-logs/ folder: standard output carries
//! Maelstrom's messages and nothing else. The node is the same code the
//! simulator runs; only the driver around it changes.
//!
//! Maelstrom's `--bin` takes a program and no arguments, so each kind of
//! node has its own small program in src/bin/ (quorate-broadcast,
//! quorate-counter, quorate-naive-kv), each one line that hands
//! `run` the function that makes its node (DECISIONS.md).

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::json::Json;
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// A node's messages as Maelstrom carries them: a JSON body each way.
pub trait Wire: Sized {
    /// The node's message from a Maelstrom body, or why it is not one.
    fn from_json(body: &Json) -> Result<Self, String>;
    /// The body for Maelstrom to carry.
    fn to_json(&self) -> Json;
}

/// Makes the node once Maelstrom's `init` has said who it is: its own
/// name, and the names of every node in the run, itself included.
pub type Make<N> = fn(&str, &[NodeId]) -> N;

/// What the adapter writes: a line for Maelstrom, or a note for the log.
#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    Line(String),
    Log(String),
    /// chapter 6: put this on the node's disk before anything after it
    Disk {
        text: String,
        whole: bool,
    },
}

/// The adapter around one node: no input or output of its own, so a test
/// can hand it lines and times and read what it would write.
pub struct Adapter<N: Node> {
    make: Make<N>,
    me: NodeId,
    node: Option<N>,
    /// (when, order set) -> the node's timer number
    timers: BTreeMap<(Millis, u64), u64>,
    set: u64,
    sent: i64,
}

impl<N: Node> Adapter<N>
where
    N::Msg: Wire,
{
    pub fn new(make: Make<N>) -> Self {
        Adapter {
            make,
            me: String::new(),
            node: None,
            timers: BTreeMap::new(),
            set: 0,
            sent: 0,
        }
    }

    /// One line from Maelstrom, at `now` milliseconds after the start.
    pub fn line(&mut self, now: Millis, text: &str) -> Vec<Out> {
        let msg = match Json::parse(text) {
            Ok(msg) => msg,
            Err(e) => return vec![Out::Log(format!("dropped a line: {e}"))],
        };
        let src = msg.get("src").and_then(Json::as_str);
        let (Some(src), Some(body)) = (src, msg.get("body")) else {
            let why = "dropped a line with no src or body";
            return vec![Out::Log(why.to_string())];
        };
        if body.get("type").and_then(Json::as_str) == Some("init") {
            return self.init(now, src, body);
        }
        let Some(node) = self.node.as_mut() else {
            let why = format!("dropped a message from {src}: no init yet");
            return vec![Out::Log(why)];
        };
        let input = match N::Msg::from_json(body) {
            Ok(m) => Input::Message {
                from: src.to_string(),
                msg: m,
            },
            Err(e) => {
                let why = format!("dropped a message from {src}: {e}");
                return vec![Out::Log(why)];
            }
        };
        let effects = node.handle(now, input);
        self.apply(now, effects)
    }

    /// `init`: Maelstrom names this node and all the others. Make the
    /// node, answer `init_ok`, and start it.
    fn init(&mut self, now: Millis, src: &str, body: &Json) -> Vec<Out> {
        let me = body.get("node_id").and_then(Json::as_str);
        let ids = body.get("node_ids").and_then(Json::as_arr);
        let id = body.get("msg_id").and_then(Json::as_i64);
        let (Some(me), Some(ids), Some(id)) = (me, ids, id) else {
            return vec![Out::Log("dropped an init it could not read".into())];
        };
        let all: Vec<NodeId> = ids
            .iter()
            .filter_map(|n| n.as_str().map(str::to_string))
            .collect();
        self.me = me.to_string();
        let mut node = (self.make)(me, &all);
        let ok = Json::obj(vec![
            ("type", Json::str("init_ok")),
            ("in_reply_to", Json::Int(id)),
        ]);
        let mut out = vec![self.line_to(src, ok)];
        let effects = node.handle(now, Input::Start);
        self.node = Some(node);
        out.append(&mut self.apply(now, effects));
        out
    }

    /// Carry out the node's effects: a message becomes a line, a timer is
    /// kept until it is due, a note goes to the log.
    fn apply(&mut self, now: Millis, effects: Vec<Effect<N::Msg>>) -> Vec<Out> {
        let mut out = Vec::new();
        for effect in effects {
            match effect {
                Effect::Send { to, msg } => {
                    out.push(self.line_to(&to, msg.to_json()));
                }
                Effect::SetTimer { id, after } => {
                    self.set += 1;
                    self.timers.insert((now + after, self.set), id);
                }
                Effect::Note(text) => out.push(Out::Log(text)),
                Effect::Persist { text, whole } => {
                    out.push(Out::Disk { text, whole })
                }
            }
        }
        out
    }

    /// One message for Maelstrom: from this node to `to`, with a fresh
    /// `msg_id` if the body has none.
    fn line_to(&mut self, to: &str, mut body: Json) -> Out {
        if let Json::Obj(map) = &mut body
            && !map.contains_key("msg_id")
        {
            self.sent += 1;
            map.insert("msg_id".to_string(), Json::Int(self.sent));
        }
        let msg = Json::obj(vec![
            ("src", Json::str(&self.me)),
            ("dest", Json::str(to)),
            ("body", body),
        ]);
        Out::Line(msg.to_string())
    }

    /// The node's name, once `init` has said it ("" before).
    pub fn me(&self) -> &str {
        &self.me
    }

    /// When the next timer is due, if any is set.
    pub fn next_due(&self) -> Option<Millis> {
        self.timers.keys().next().map(|(at, _)| *at)
    }

    /// Fire every timer due by `now`, earliest first.
    pub fn due(&mut self, now: Millis) -> Vec<Out> {
        let mut out = Vec::new();
        while let Some(entry) = self.timers.first_entry() {
            if entry.key().0 > now {
                break;
            }
            let id = entry.remove();
            let Some(node) = self.node.as_mut() else {
                break;
            };
            let effects = node.handle(now, Input::Timer(id));
            out.append(&mut self.apply(now, effects));
        }
        out
    }
}

/// Run a node under Maelstrom: read lines until standard input closes.
/// One thread reads standard input; this one runs the node, so the node
/// is only ever handed one input at a time.
///
/// Chapter 6: with `QUORATE_DATA=DIR` set, each node's `Persist` effects
/// go to `DIR/NAME.wal`, synced before the lines after them are written
/// (crate::disk). Maelstrom 0.2.4 never restarts a node (its only nemesis
/// cuts the network), so the file is written and never read back; give
/// each run an empty folder. Without `QUORATE_DATA` nothing is written.
pub fn run<N: Node>(name: &str, make: Make<N>) -> ExitCode
where
    N::Msg: Wire,
{
    let (lines, inbox) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as Millis;
    let mut adapter = Adapter::new(make);
    let mut stdout = io::stdout().lock();
    let data = std::env::var_os("QUORATE_DATA").map(std::path::PathBuf::from);
    let mut wal: Option<crate::disk::Wal> = None;
    loop {
        let got = match adapter.next_due() {
            Some(at) => {
                let wait = Duration::from_millis(at.saturating_sub(now()));
                inbox.recv_timeout(wait)
            }
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut out = match got {
            Ok(line) => adapter.line(now(), &line),
            Err(RecvTimeoutError::Timeout) => Vec::new(),
            Err(RecvTimeoutError::Disconnected) => return ExitCode::SUCCESS,
        };
        out.append(&mut adapter.due(now()));
        for o in out {
            match o {
                Out::Line(l) => {
                    if writeln!(stdout, "{l}")
                        .and_then(|_| stdout.flush())
                        .is_err()
                    {
                        return ExitCode::FAILURE;
                    }
                }
                Out::Log(note) => eprintln!("{name}: {note}"),
                Out::Disk { text, whole } => {
                    let Some(dir) = &data else { continue };
                    if wal.is_none() {
                        match crate::disk::Wal::open(dir, adapter.me()) {
                            Ok((w, _)) => wal = Some(w),
                            Err(e) => {
                                eprintln!("{name}: {e}");
                                return ExitCode::FAILURE;
                            }
                        }
                    }
                    let Some(w) = wal.as_mut() else { continue };
                    let done = match whole {
                        true => w.replace(&text),
                        false => w.append(&text),
                    };
                    if let Err(e) = done {
                        // a node that cannot keep its word must not answer
                        eprintln!("{name}: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
        }
    }
}

/// A whole number from a body, or why not.
pub fn int(body: &Json, key: &str) -> Result<i64, String> {
    body.get(key)
        .and_then(Json::as_i64)
        .ok_or_else(|| format!("no whole number {key:?}"))
}

/// A list of whole numbers from a body, or why not.
pub fn ints(body: &Json, key: &str) -> Result<Vec<i64>, String> {
    let list = body.get(key).and_then(Json::as_arr);
    let list = list.ok_or_else(|| format!("no list {key:?}"))?;
    list.iter()
        .map(|v| v.as_i64().ok_or_else(|| format!("{key:?}: not a number")))
        .collect()
}

/// The body's `type`, or why there is none.
pub fn kind(body: &Json) -> Result<&str, String> {
    body.get("type")
        .and_then(Json::as_str)
        .ok_or_else(|| "no type".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt;

    /// A node for the tests: answers "ping" with "pong", and sends "tick"
    /// to n1 each time its timer fires.
    struct Pinger;

    #[derive(Clone, Debug, PartialEq)]
    enum Msg {
        Ping(i64),
        Pong(i64),
        Tick,
    }

    impl fmt::Display for Msg {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "{self:?}")
        }
    }

    impl Wire for Msg {
        fn from_json(body: &Json) -> Result<Msg, String> {
            match kind(body)? {
                "ping" => Ok(Msg::Ping(int(body, "msg_id")?)),
                other => Err(format!("unknown type {other:?}")),
            }
        }
        fn to_json(&self) -> Json {
            match self {
                Msg::Pong(id) => Json::obj(vec![
                    ("type", Json::str("pong")),
                    ("in_reply_to", Json::Int(*id)),
                ]),
                _ => Json::obj(vec![("type", Json::str("tick"))]),
            }
        }
    }

    impl Node for Pinger {
        type Msg = Msg;
        fn handle(&mut self, _: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
            match input {
                Input::Start => vec![Effect::SetTimer { id: 7, after: 100 }],
                Input::Message {
                    from,
                    msg: Msg::Ping(id),
                } => vec![Effect::Send {
                    to: from,
                    msg: Msg::Pong(id),
                }],
                Input::Timer(7) => vec![
                    Effect::Send {
                        to: "n1".into(),
                        msg: Msg::Tick,
                    },
                    Effect::Note("ticked".into()),
                ],
                _ => vec![],
            }
        }
        fn status(&self) -> String {
            String::new()
        }
    }

    fn make(_: &str, _: &[NodeId]) -> Pinger {
        Pinger
    }

    const INIT: &str = r#"{"src":"c0","dest":"n0","body":{"type":"init","node_id":"n0","node_ids":["n0","n1"],"msg_id":1}}"#;

    #[test]
    fn init_then_a_reply_then_a_timer() {
        let mut a = Adapter::new(make);
        let out = a.line(0, INIT);
        assert_eq!(
            out,
            vec![Out::Line(
                r#"{"body":{"in_reply_to":1,"msg_id":1,"type":"init_ok"},"dest":"c0","src":"n0"}"#
                    .into()
            )]
        );
        assert_eq!(a.next_due(), Some(100));
        let ping =
            r#"{"src":"c1","dest":"n0","body":{"type":"ping","msg_id":5}}"#;
        assert_eq!(
            a.line(30, ping),
            vec![Out::Line(
                r#"{"body":{"in_reply_to":5,"msg_id":2,"type":"pong"},"dest":"c1","src":"n0"}"#
                    .into()
            )]
        );
        assert_eq!(a.due(99), vec![]);
        let fired = a.due(100);
        assert_eq!(fired.len(), 2);
        assert_eq!(fired[1], Out::Log("ticked".into()));
        assert_eq!(a.next_due(), None);
    }

    #[test]
    fn bad_lines_are_logged_not_panics() {
        let mut a = Adapter::new(make);
        let early =
            r#"{"src":"c1","dest":"n0","body":{"type":"ping","msg_id":5}}"#;
        for bad in ["", "not json", r#"{"src":"c1"}"#, early] {
            let out = a.line(0, bad);
            assert!(matches!(out.as_slice(), [Out::Log(_)]), "{bad}");
        }
        a.line(0, INIT);
        let unknown = r#"{"src":"c1","dest":"n0","body":{"type":"dance"}}"#;
        assert_eq!(
            a.line(1, unknown),
            vec![Out::Log(
                "dropped a message from c1: unknown type \"dance\"".into()
            )]
        );
    }
}
