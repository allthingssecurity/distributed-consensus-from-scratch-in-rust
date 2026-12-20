//! Chapter 3: the smallest network driver, for the gossip node on real
//! machines. Each message is one UDP datagram holding one line of JSON,
//! `{"src":"london","body":{...}}`, the body as Maelstrom would carry it
//! (the node's `Wire`). UDP sends a datagram to an address and port and
//! promises nothing more: it may be lost, copied or arrive out of order,
//! which is the network the simulator has played since chapter 1, and the
//! one gossip was written for. Chapter 4 runs Raft's election on the
//! same driver: Raft, too, was written for a network that loses messages.
//!
//! The node's name and its peers come from the environment, as
//! `world.sh start` sets it: `QUORATE_LISTEN` (this node's address and
//! port) and `QUORATE_PEERS` (`name=address:port,...`, this node
//! included). Every line it prints names nodes, never addresses.

use std::collections::BTreeMap;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::copies::EVERY;
use crate::json::Json;
use crate::maelstrom::Wire;
use crate::node::{Effect, Input, Millis, Node, NodeId};
use crate::sim::secs;

/// What a run does: when it starts (milliseconds since 1970, the same
/// moment for every machine), how long it lasts, and the customers'
/// requests, each at a time after the start and at a node.
pub struct Plan<M> {
    pub start_at: u64,
    pub until: Millis,
    pub customers: Vec<(Millis, NodeId, M)>,
    /// messages for which this says true are not printed when they
    /// arrive (chapter 4's heartbeats)
    pub hide: fn(&M) -> bool,
    /// print the node's status line each time it changes (gossip's
    /// slips); chapter 4's nodes say what changed in their own notes
    pub changes: bool,
    /// chapter 6: the folder for the node's disk, `DIR/NAME.wal`
    /// (crate::disk). If the file is there when the node starts, the node
    /// restarts from it. None: the node's `Persist` effects are dropped
    /// and it keeps everything in memory, as chapters 3 to 5 did.
    pub data: Option<std::path::PathBuf>,
}

/// For a plan that prints every message.
pub fn show_all<M>(_: &M) -> bool {
    false
}

/// This machine's clock, in milliseconds since 1970.
pub fn wall() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as u64)
}

/// `QUORATE_PEERS`, `name=address:port,...`, as a table.
pub fn peers(text: &str) -> Result<BTreeMap<NodeId, SocketAddr>, String> {
    let mut out = BTreeMap::new();
    for part in text.split(',').filter(|p| !p.is_empty()) {
        let Some((name, addr)) = part.split_once('=') else {
            return Err(format!("peer {part:?} is not name=address:port"));
        };
        let addr: SocketAddr = addr
            .parse()
            .map_err(|_| format!("peer {name}: not an address and port"))?;
        out.insert(name.to_string(), addr);
    }
    Ok(out)
}

/// Run the node made by `make` until the plan's end, printing a trace.
pub fn run<N: Node>(
    make: impl FnOnce(&str, &[NodeId]) -> N,
    plan: Plan<N::Msg>,
) -> Result<(), String>
where
    N::Msg: Wire,
{
    let env = |k: &str| std::env::var(k).map_err(|_| format!("{k} is not set"));
    let table = peers(&env("QUORATE_PEERS")?)?;
    let listen: SocketAddr = env("QUORATE_LISTEN")?
        .parse()
        .map_err(|_| "QUORATE_LISTEN is not an address and port".to_string())?;
    let me = table
        .iter()
        .find(|(_, a)| **a == listen)
        .map(|(n, _)| n.clone())
        .ok_or("QUORATE_LISTEN is not in QUORATE_PEERS")?;
    let all: Vec<NodeId> = table.keys().cloned().collect();
    let names: BTreeMap<SocketAddr, NodeId> =
        table.iter().map(|(n, a)| (*a, n.clone())).collect();
    let sock = UdpSocket::bind(listen).map_err(|e| format!("bind: {e}"))?;
    let mut node = make(&me, &all);
    let mut wal = None;
    if let Some(dir) = &plan.data {
        let (w, held) = crate::disk::Wal::open(dir, &me)?;
        if !held.is_empty() {
            node.restart(&held).map_err(|e| format!("{me}.wal: {e}"))?;
        }
        wal = Some(w);
    }
    let mut customers: Vec<_> = plan
        .customers
        .into_iter()
        .filter(|(_, at, _)| *at == me)
        .map(|(t, _, m)| (t, m))
        .collect();
    customers.sort_by_key(|(t, _)| *t);
    customers.reverse(); // the next one last, to pop
    // wait for the common start
    while wall() < plan.start_at {
        let left = plan.start_at - wall();
        std::thread::sleep(Duration::from_millis(left.min(1000)));
    }
    // chapter 7: from the start on, time is counted on the monotonic
    // clock (Instant), which a time server may run a little fast or slow
    // but never sets back, as it may set the wall clock back (chapter 2).
    // A lease is measured on it.
    let began = Instant::now();
    let late = wall().saturating_sub(plan.start_at);
    let now = || late + began.elapsed().as_millis() as u64;
    let say =
        |t: Millis, what: String| println!("t={} {me:<8} {what}", secs(t));
    let mut timers: BTreeMap<(Millis, u64), u64> = BTreeMap::new();
    let mut set = 0u64;
    let mut held = node.status();
    let mut inputs: Vec<Input<N::Msg>> = vec![Input::Start];
    let mut buf = vec![0u8; 65_536];
    loop {
        let t = now();
        for input in inputs.drain(..) {
            for effect in node.handle(t, input) {
                match effect {
                    Effect::Send { to, msg } => match table.get(&to) {
                        Some(addr) => {
                            let line = Json::obj(vec![
                                ("src", Json::str(&me)),
                                ("body", msg.to_json()),
                            ]);
                            // a datagram that cannot go is lost, as any can be
                            let _ =
                                sock.send_to(line.to_string().as_bytes(), addr);
                        }
                        None => say(t, format!("to {to}: {msg}")),
                    },
                    Effect::SetTimer { id, after } => {
                        set += 1;
                        timers.insert((t + after, set), id);
                    }
                    Effect::Note(note) => say(t, note),
                    Effect::Persist { text, whole } => {
                        if let Some(w) = wal.as_mut() {
                            // on the disk before any later effect: a
                            // node that cannot keep its word stops here
                            match whole {
                                true => w.replace(&text)?,
                                false => w.append(&text)?,
                            }
                        }
                    }
                }
            }
        }
        let status = node.status();
        if status != held {
            if plan.changes {
                say(t, status.clone());
            }
            held = status;
        }
        if t >= plan.until {
            println!("at the end (t={}): {me} {held}", secs(t));
            return Ok(());
        }
        // the next thing due: a timer, a customer, or the end
        let mut due = plan.until;
        if let Some(((at, _), _)) = timers.first_key_value() {
            due = due.min(*at);
        }
        if let Some((at, _)) = customers.last() {
            due = due.min(*at);
        }
        let t = now();
        if due > t {
            let wait = Duration::from_millis(due - t);
            sock.set_read_timeout(Some(wait))
                .map_err(|e| e.to_string())?;
            if let Ok((n, from)) = sock.recv_from(&mut buf) {
                let who = names.get(&from).cloned();
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                match (who, decode::<N::Msg>(&text)) {
                    (Some(who), Ok((src, msg))) if who == src => {
                        if !(plan.hide)(&msg) {
                            say(now(), format!("from {src}: {msg}"));
                        }
                        inputs.push(Input::Message { from: src, msg });
                    }
                    (Some(who), Err(e)) => {
                        say(
                            now(),
                            format!("dropped a datagram from {who}: {e}"),
                        );
                    }
                    _ => say(now(), "dropped a datagram from no peer".into()),
                }
            }
        }
        let t = now();
        while let Some(entry) = timers.first_entry() {
            if entry.key().0 > t {
                break;
            }
            inputs.push(Input::Timer(entry.remove()));
        }
        while customers.last().is_some_and(|(at, _)| *at <= t) {
            if let Some((_, msg)) = customers.pop() {
                say(t, format!("customer: {msg}"));
                let from = "customer".to_string();
                inputs.push(Input::Message { from, msg });
            }
        }
    }
}

/// A datagram's sender and message.
fn decode<M: Wire>(text: &str) -> Result<(NodeId, M), String> {
    let line = Json::parse(text)?;
    let src = line.get("src").and_then(Json::as_str).ok_or("no src")?;
    let body = line.get("body").ok_or("no body")?;
    Ok((src.to_string(), M::from_json(body)?))
}

/// `quorate gossip`: the chapter's gossip node over UDP.
///   quorate gossip --start-at MS --until SECONDS --slip NODE:SLIP:AT_MS ...
/// `--start-at` is milliseconds since 1970 (`now+2000` is two seconds
/// from now on this machine's clock); each `--slip` is a customer handing
/// slip SLIP to node NODE, AT_MS after the start.
pub fn gossip_main(args: &[String]) -> Result<(), String> {
    let mut plan = Plan {
        start_at: wall() + 1000,
        until: 10_000,
        customers: Vec::new(),
        hide: show_all,
        changes: true,
        data: None,
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it.next().ok_or(format!("{flag} needs a value"))?;
        let num = |s: &str| {
            s.parse::<u64>().map_err(|_| format!("{s:?}: not a number"))
        };
        match flag.as_str() {
            "--start-at" => {
                plan.start_at = match value.strip_prefix("now+") {
                    Some(ms) => wall() + num(ms)?,
                    None => num(value)?,
                }
            }
            "--until" => plan.until = num(value)? * 1000,
            "--slip" => {
                let parts: Vec<&str> = value.split(':').collect();
                let [node, slip, at] = parts[..] else {
                    return Err(format!("--slip {value}: not NODE:SLIP:AT_MS"));
                };
                let slip = num(slip)? as i64;
                let msg = crate::gossip::Msg::Broadcast { id: slip, slip };
                plan.customers.push((num(at)?, node.to_string(), msg));
            }
            _ => return Err(format!("no option {flag}")),
        }
    }
    run(|me, all| crate::gossip::Gossip::new(me, all, EVERY), plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peers_table() {
        let t = peers("ruth=127.0.0.1:4721,tom=127.0.0.1:4722").unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t["tom"].port(), 4722);
        assert!(peers("ruth=4721").is_err());
        assert!(peers("ruth").is_err());
    }

    #[test]
    fn a_datagram_names_its_sender() {
        let text = r#"{"body":{"slips":[1,3],"type":"gossip"},"src":"london"}"#;
        let (src, msg) = decode::<crate::gossip::Msg>(text).unwrap();
        assert_eq!(src, "london");
        assert_eq!(msg, crate::gossip::Msg::Gossip { slips: vec![1, 3] });
        assert!(decode::<crate::gossip::Msg>("{\"src\":\"x\"}").is_err());
    }
}
