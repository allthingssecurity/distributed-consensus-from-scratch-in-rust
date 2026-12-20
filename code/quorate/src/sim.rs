//! The seeded simulator: many nodes, one pretend clock, one event queue.
//!
//! The simulator is a driver: it hands each node its inputs and carries out
//! its effects. Nothing in it waits for real time. The event queue holds
//! every event still to happen, in time order; the simulator takes the
//! earliest, moves its clock to that event's time, hands it to its node,
//! and queues whatever the node's effects make happen next. Every choice
//! the network makes (lose a message, copy it, how long it takes) and every
//! crash it plants comes from the seed, so a run replays exactly.
//!
//! Each node has its own till clock (chapter 2). The simulator's clock is
//! the true time, printed on every trace line; a node is handed its own
//! till's reading, which drifts from the true time at a set rate.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::clock::{TillClock, clock_time};
use crate::node::{Effect, Input, Millis, Node, NodeId};
use crate::rng::Stream;
use crate::wan::Wan;

/// The faults the simulator makes, as rates. Each message draws its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Faults {
    /// percent of messages lost on the way
    pub lose: u64,
    /// percent of messages that arrive twice
    pub duplicate: u64,
    /// each copy takes from `delay.0` to `delay.1` milliseconds
    pub delay: (Millis, Millis),
    /// percent chance that a node crashes during the run ...
    pub crash: u64,
    /// ... at a time from 0 to `crash_within` milliseconds
    pub crash_within: Millis,
}

impl Faults {
    /// A network that loses nothing and takes `delay` every time.
    pub fn none(delay: Millis) -> Faults {
        Faults {
            lose: 0,
            duplicate: 0,
            delay: (delay, delay),
            crash: 0,
            crash_within: 0,
        }
    }
}

impl fmt::Display for Faults {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "lose {}%, duplicate {}%, delay {}..{} ms, crash {}%",
            self.lose, self.duplicate, self.delay.0, self.delay.1, self.crash
        )?;
        if self.crash > 0 {
            write!(f, " within {} ms", self.crash_within)?;
        }
        Ok(())
    }
}

/// Two groups that cannot reach each other: every message sent from a
/// node in `side` to one outside it, or back, from `from` until just
/// before `until` (milliseconds), is lost.
#[derive(Clone, Debug)]
pub struct Cut {
    pub side: Vec<NodeId>,
    pub from: Millis,
    pub until: Millis,
}

/// A cut in one direction only: every message from `from` to `to` is
/// lost from `start` until just before `until`, while messages from `to`
/// to `from` still arrive (chapter 4).
#[derive(Clone, Debug)]
pub struct OneWay {
    pub from: NodeId,
    pub to: NodeId,
    pub start: Millis,
    pub until: Millis,
}

/// Something that will happen to one node.
#[derive(Clone, Debug)]
enum Event<M> {
    Start,
    /// a message arrives: `number` is the simulator's count of messages
    /// sent, or None for a message from a customer, which has no network
    /// to cross
    Arrive {
        number: Option<u64>,
        from: NodeId,
        msg: M,
    },
    Timer(u64),
    Crash,
    /// chapter 6: a crashed node's process starts again, with what its
    /// disk holds (`keep`) or with nothing on it
    Restart {
        keep: bool,
    },
    /// the node's till clock is set right to the true time (chapter 2)
    SetRight,
}

/// The event queue: (time, order queued) -> (node, event). A BTreeMap
/// keeps its keys sorted, so the first entry is the earliest event, and
/// two events at one time keep the order they were queued in.
type Queue<M> = BTreeMap<(Millis, u64), (NodeId, Event<M>)>;

/// The simulator, running nodes of one kind, `N`.
pub struct Sim<N: Node> {
    /// the pretend clock, in milliseconds
    pub now: Millis,
    /// every line printed so far
    pub trace: Vec<String>,
    seed: String,
    faults: Faults,
    nodes: BTreeMap<NodeId, N>,
    queue: Queue<N::Msg>,
    queued: u64,
    sent: u64,
    cuts: Vec<Cut>,
    one_way: Vec<OneWay>,
    /// measured delays between places (chapter 4), in place of
    /// `faults.delay` for the shops it places
    wan: Option<Wan>,
    /// messages for which this says true are not printed (chapter 4's
    /// heartbeats); they are still numbered, lost and delayed as any other
    hidden: Option<fn(&N::Msg) -> bool>,
    crashed: BTreeSet<NodeId>,
    /// chapter 6: what each node's `Persist` effects have put on its disk
    disks: BTreeMap<NodeId, String>,
    /// the nodes whose `Persist` effects print as "on disk:" lines
    disk_lines: BTreeSet<NodeId>,
    /// each node's till clock; a node with none reads the true time
    clocks: BTreeMap<NodeId, TillClock>,
    lose: Stream,
    copy: Stream,
    delay: Stream,
    crash: Stream,
    /// print "timer N set" and "timer N fires" lines (chapter 3's gossip
    /// rounds turn them off: a timer every round says nothing new)
    timer_lines: bool,
    /// chapter 7: what customers said at the counters and what they were
    /// told, in the order it happened (a linearizability checker's history)
    pub counter: Vec<Said<N::Msg>>,
    /// chapter 8: no trace lines at all (`quiet`)
    quiet: bool,
}

/// Chapter 7: one thing said at a counter: a customer's request
/// (`asked`), or the shop's answer to a customer.
#[derive(Clone, Debug)]
pub struct Said<M> {
    /// the true time
    pub at: Millis,
    /// the shop
    pub node: NodeId,
    pub msg: M,
    pub asked: bool,
}

/// t=1.204: milliseconds as seconds, three decimals.
pub fn secs(ms: Millis) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

impl<N: Node> Sim<N> {
    pub fn new(seed: &str, faults: Faults) -> Sim<N> {
        Sim {
            now: 0,
            trace: Vec::new(),
            seed: seed.to_string(),
            faults,
            nodes: BTreeMap::new(),
            queue: BTreeMap::new(),
            queued: 0,
            sent: 0,
            cuts: Vec::new(),
            one_way: Vec::new(),
            wan: None,
            hidden: None,
            crashed: BTreeSet::new(),
            disks: BTreeMap::new(),
            disk_lines: BTreeSet::new(),
            clocks: BTreeMap::new(),
            lose: Stream::new(seed, "lose"),
            copy: Stream::new(seed, "duplicate"),
            delay: Stream::new(seed, "delay"),
            crash: Stream::new(seed, "crash"),
            timer_lines: true,
            counter: Vec::new(),
            quiet: false,
        }
    }

    /// Leave timer lines out of the trace (chapter 3).
    pub fn hide_timers(&mut self) {
        self.timer_lines = false;
    }

    /// The seed word and the fault rates, for a run's first line.
    pub fn describe(&self) -> String {
        let mut s = format!("seed {}; faults: {}", self.seed, self.faults);
        if self.wan.is_some() {
            s += " (measured delays below replace the delay)";
        }
        s
    }

    /// Add a node. It starts at time 0; the seed says if it crashes.
    pub fn add(&mut self, name: &str, node: N) {
        self.nodes.insert(name.to_string(), node);
        self.push(0, name, Event::Start);
        // both draws for every node, whatever the first says
        let crashes = self.crash.chance(self.faults.crash);
        let at = self.crash.between(0, self.faults.crash_within);
        if crashes {
            self.push(at, name, Event::Crash);
        }
    }

    /// A customer at `node`'s till at time `at`, saying `msg`.
    pub fn customer(&mut self, at: Millis, node: &str, msg: N::Msg) {
        let from = "customer".to_string();
        let event = Event::Arrive {
            number: None,
            from,
            msg,
        };
        self.push(at, node, event);
    }

    /// Delays between places from a measured table (chapter 4).
    pub fn set_wan(&mut self, wan: Wan) {
        self.wan = Some(wan);
    }

    /// Leave out of the trace every message `hide` says true for.
    pub fn hide_messages(&mut self, hide: fn(&N::Msg) -> bool) {
        self.hidden = Some(hide);
    }

    /// Lose every message from one node to another for a while, in that
    /// direction only (chapter 4).
    pub fn cut_one_way(&mut self, cut: OneWay) {
        self.one_way.push(cut);
    }

    /// Cut the network in two for a while.
    pub fn cut(&mut self, cut: Cut) {
        self.cuts.push(cut);
    }

    /// End every cut, both kinds, now (chapter 5's scenarios heal at a
    /// moment a run chooses, not at a time fixed in advance).
    pub fn heal(&mut self) {
        let now = self.now;
        for c in &mut self.cuts {
            c.until = c.until.min(now);
        }
        for c in &mut self.one_way {
            c.until = c.until.min(now);
        }
    }

    /// Crash `node` at time `at`: from then on it takes no input.
    pub fn crash_at(&mut self, at: Millis, node: &str) {
        self.push(at, node, Event::Crash);
    }

    /// Chapter 6: start a crashed `node` again at time `at`. With `keep`
    /// its disk is as its `Persist` effects left it; without, the disk
    /// is empty, as if the node had never written anything there (the
    /// nodes of chapters 1 to 5 kept everything in memory).
    pub fn restart_at(&mut self, at: Millis, node: &str, keep: bool) {
        self.push(at, node, Event::Restart { keep });
    }

    /// What `node`'s disk holds now (chapter 6).
    pub fn disk(&self, node: &str) -> &str {
        self.disks.get(node).map_or("", |d| d.as_str())
    }

    /// Print an "on disk:" line for each of `node`'s `Persist` effects
    /// (chapter 6).
    pub fn show_disk(&mut self, node: &str) {
        self.disk_lines.insert(node.to_string());
    }

    /// Give `node` a till clock of its own (chapter 2).
    pub fn set_clock(&mut self, node: &str, clock: TillClock) {
        self.clocks.insert(node.to_string(), clock);
    }

    /// Set `node`'s till clock right at true time `at`, as a time server
    /// would: a fast till's reading jumps back.
    pub fn set_right_at(&mut self, at: Millis, node: &str) {
        self.push(at, node, Event::SetRight);
    }

    /// What `node`'s own till reads now.
    pub fn reading(&self, node: &str) -> Millis {
        self.clocks
            .get(node)
            .map_or(self.now, |c| c.reading(self.now))
    }

    pub fn node(&self, name: &str) -> Option<&N> {
        self.nodes.get(name)
    }

    pub fn nodes(&self) -> impl Iterator<Item = (&NodeId, &N)> {
        self.nodes.iter()
    }

    fn push(&mut self, at: Millis, node: &str, event: Event<N::Msg>) {
        self.queued += 1;
        self.queue
            .insert((at, self.queued), (node.to_string(), event));
    }

    fn log(&mut self, who: &str, what: String) {
        if self.quiet {
            return;
        }
        let line = format!("t={} {who:<8} {what}", secs(self.now));
        self.trace.push(line);
    }

    /// Take events, earliest first, until the queue is empty or the next
    /// one is later than `until` milliseconds.
    pub fn run(&mut self, until: Millis) {
        while self.next(until) {}
    }

    /// Chapter 8: take the one earliest event, if it is not later than
    /// `until`; false if there was none. A test that checks its rules
    /// after every event runs the simulator one `next` at a time.
    pub fn next(&mut self, until: Millis) -> bool {
        let Some(entry) = self.queue.first_entry() else {
            return false;
        };
        if entry.key().0 > until {
            return false;
        }
        let ((at, _), (node, event)) = entry.remove_entry();
        self.now = at;
        self.step(node, event);
        true
    }

    /// Chapter 8: change the fault rates from now on (the hunt stops its
    /// faults part way through a run). Every message still draws from
    /// the same streams, so the seed still decides everything.
    pub fn set_faults(&mut self, faults: Faults) {
        self.faults = faults;
    }

    /// Chapter 8: keep no trace lines. The hunt runs thousands of seeds
    /// and prints the trace of none of them; a replay keeps it.
    pub fn quiet(&mut self) {
        self.quiet = true;
    }

    /// One event: turn it into the node's input, hand it over, and carry
    /// out the effects the node gives back.
    fn step(&mut self, node: NodeId, event: Event<N::Msg>) {
        if let Event::Restart { keep } = event {
            self.restart(&node, keep);
            return;
        }
        if let Event::Arrive {
            number: None, msg, ..
        } = &event
        {
            self.counter.push(Said {
                at: self.now,
                node: node.clone(),
                msg: msg.clone(),
                asked: true,
            });
        }
        if self.crashed.contains(&node) {
            if let Event::Arrive { number, msg, .. } = event
                && !self.hides(&msg)
            {
                let what = match number {
                    Some(n) => format!("message {n}"),
                    None => "the customer".to_string(),
                };
                self.log("sim", format!("{what} dropped: {node} is down"));
            }
            return;
        }
        let input = match event {
            Event::Start => Input::Start,
            Event::Arrive { number, from, msg } => {
                let what = match number {
                    Some(n) => format!("message {n} from {from}: {msg}"),
                    None => format!("{from}: {msg}"),
                };
                if !self.hides(&msg) {
                    self.log(&node, what);
                }
                Input::Message { from, msg }
            }
            Event::Timer(id) => {
                if self.timer_lines {
                    self.log(&node, format!("timer {id} fires"));
                }
                Input::Timer(id)
            }
            Event::Crash => {
                self.crashed.insert(node.clone());
                self.log("sim", format!("{node} crashes"));
                return;
            }
            Event::Restart { .. } => return, // taken above
            Event::SetRight => {
                self.set_right(&node);
                return;
            }
        };
        // the node is told the time its own till reads, not the true time
        let now = self.reading(&node);
        let Some(n) = self.nodes.get_mut(&node) else {
            return;
        };
        for effect in n.handle(now, input) {
            self.apply(&node, effect);
        }
    }

    /// A crashed node's process starts again: the node is handed its disk
    /// and then started, as at time 0.
    fn restart(&mut self, node: &str, keep: bool) {
        if !self.crashed.contains(node) {
            return;
        }
        if !keep {
            self.disks.remove(node);
        }
        let disk = self.disk(node).to_string();
        let records = disk.lines().count();
        let what = match (keep, records) {
            (false, _) => "with nothing on its disk".to_string(),
            (true, 1) => "and reads its disk: 1 record".to_string(),
            (true, n) => format!("and reads its disk: {n} records"),
        };
        self.log("sim", format!("{node} restarts {what}"));
        let Some(n) = self.nodes.get_mut(node) else {
            return;
        };
        if let Err(e) = n.restart(&disk) {
            self.log("sim", format!("{node} cannot restart: {e}"));
            return;
        }
        self.crashed.remove(node);
        let now = self.reading(node);
        let effects = match self.nodes.get_mut(node) {
            Some(n) => n.handle(now, Input::Start),
            None => return,
        };
        for effect in effects {
            self.apply(node, effect);
        }
    }

    fn set_right(&mut self, node: &str) {
        let was = self.reading(node);
        if let Some(clock) = self.clocks.get_mut(node) {
            clock.set_at = self.now as i64;
        }
        let what = format!(
            "{node}'s till set right: {} to {}",
            clock_time(was),
            clock_time(self.reading(node))
        );
        self.log("sim", what);
    }

    fn apply(&mut self, node: &str, effect: Effect<N::Msg>) {
        match effect {
            Effect::Send { to, msg } if !self.nodes.contains_key(&to) => {
                // a customer at the counter: no network to cross
                self.log(node, format!("to {to}: {msg}"));
                self.counter.push(Said {
                    at: self.now,
                    node: node.to_string(),
                    msg,
                    asked: false,
                });
            }
            Effect::Send { to, msg } => self.send(node, &to, msg),
            Effect::SetTimer { id, after } => {
                let at = self.now + after;
                if self.timer_lines {
                    let set = format!("timer {id} set for t={}", secs(at));
                    self.log(node, set);
                }
                self.push(at, node, Event::Timer(id));
            }
            Effect::Note(text) => self.log(node, text),
            Effect::Persist { text, whole } => {
                if self.disk_lines.contains(node) {
                    let records: Vec<&str> = text.lines().collect();
                    let how = if whole { "the whole disk now: " } else { "" };
                    let what = format!("on disk: {how}{}", records.join("; "));
                    self.log(node, what);
                }
                let disk = self.disks.entry(node.to_string()).or_default();
                if whole {
                    disk.clear();
                }
                disk.push_str(&text);
            }
        }
    }

    /// The network: number the message, then let the seed say whether it
    /// is lost, whether it is copied, and how long each copy takes.
    fn send(&mut self, from: &str, to: &str, msg: N::Msg) {
        self.sent += 1;
        let n = self.sent;
        // every draw for every message, so that one kind of fault never
        // moves another kind's numbers
        let lost = self.lose.chance(self.faults.lose);
        let copied = self.copy.chance(self.faults.duplicate);
        let wan = self.wan.as_ref().and_then(|w| w.delay(from, to));
        let (lo, hi) = wan.unwrap_or(self.faults.delay);
        let first = self.delay.between(lo, hi);
        let second = self.delay.between(lo, hi);
        let shown = !self.hides(&msg);
        if shown {
            self.log(from, format!("message {n} to {to}: {msg}"));
        }
        if self.cut_between(from, to) {
            if shown {
                let why =
                    format!("message {n} lost: {from} and {to} are cut off");
                self.log("sim", why);
            }
            return;
        }
        if self.cut_from(from, to) {
            if shown {
                let why = format!("message {n} lost: {from} cannot reach {to}");
                self.log("sim", why);
            }
            return;
        }
        if lost {
            if shown {
                self.log("sim", format!("message {n} lost"));
            }
            return;
        }
        let event = |m| Event::Arrive {
            number: Some(n),
            from: from.to_string(),
            msg: m,
        };
        self.push(self.now + first, to, event(msg.clone()));
        if copied {
            if shown {
                self.log("sim", format!("message {n} duplicated"));
            }
            self.push(self.now + second, to, event(msg));
        }
    }

    fn hides(&self, msg: &N::Msg) -> bool {
        self.hidden.is_some_and(|hide| hide(msg))
    }

    fn cut_from(&self, from: &str, to: &str) -> bool {
        self.one_way.iter().any(|c| {
            c.from == from
                && c.to == to
                && c.start <= self.now
                && self.now < c.until
        })
    }

    fn cut_between(&self, a: &str, b: &str) -> bool {
        self.cuts.iter().any(|c| {
            let inside = |x: &str| c.side.iter().any(|s| s == x);
            inside(a) != inside(b) && c.from <= self.now && self.now < c.until
        })
    }

    /// The last lines of a run: the time, then each node's status.
    /// Has `node` crashed?
    pub fn is_down(&self, node: &str) -> bool {
        self.crashed.contains(node)
    }

    pub fn finish(&mut self) -> Vec<String> {
        let mut out = vec![format!("at the end (t={}):", secs(self.now))];
        for (name, node) in &self.nodes {
            out.push(format!("  {name:<8} {}", node.status()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A node for the tests: on "ping" from anyone it answers "pong".
    struct Echo {
        pongs: u32,
    }

    impl Node for Echo {
        type Msg = &'static str;
        fn handle(
            &mut self,
            _: Millis,
            input: Input<&'static str>,
        ) -> Vec<Effect<&'static str>> {
            match input {
                Input::Message { from, msg: "ping" } => {
                    vec![Effect::Send {
                        to: from,
                        msg: "pong",
                    }]
                }
                Input::Message { msg: "pong", .. } => {
                    self.pongs += 1;
                    vec![]
                }
                _ => vec![],
            }
        }
        fn status(&self) -> String {
            format!("{} pongs", self.pongs)
        }
    }

    /// 20 pings from a to b, at 10 ms apart, through a pinger node.
    fn run(seed: &str, faults: Faults) -> Sim<Echo> {
        let mut sim = Sim::new(seed, faults);
        sim.add("a", Echo { pongs: 0 });
        sim.add("b", Echo { pongs: 0 });
        for i in 0..20 {
            // b's customer says "ping": b pings a, and a answers b
            sim.push(
                i * 10,
                "a",
                Event::Arrive {
                    number: None,
                    from: "b".into(),
                    msg: "ping",
                },
            );
        }
        sim.run(10_000);
        sim
    }

    #[test]
    fn no_faults_every_message_arrives_on_time() {
        let sim = run("swaledale", Faults::none(60));
        assert_eq!(sim.node("b").map(|n| n.pongs), Some(20));
        // the last ping is at 190 ms; its pong takes 60 ms
        assert_eq!(sim.now, 250);
    }

    #[test]
    fn same_seed_same_trace() {
        let faults = Faults {
            lose: 20,
            duplicate: 10,
            delay: (20, 300),
            crash: 0,
            crash_within: 0,
        };
        let one = run("swaledale", faults.clone()).trace;
        let two = run("swaledale", faults.clone()).trace;
        assert_eq!(one, two);
        assert_ne!(one, run("heather", faults).trace);
    }

    #[test]
    fn losses_and_copies_show_in_the_trace() {
        let faults = Faults {
            lose: 30,
            duplicate: 30,
            delay: (20, 300),
            crash: 0,
            crash_within: 0,
        };
        let sim = run("swaledale", faults);
        let count =
            |w: &str| sim.trace.iter().filter(|l| l.contains(w)).count();
        assert!(count(" lost") > 0);
        assert!(count(" duplicated") > 0);
        let pongs = sim.node("b").map(|n| n.pongs).unwrap_or(0);
        assert_eq!(pongs as usize, 20 - count(" lost") + count(" duplicated"));
    }

    #[test]
    fn delays_can_reorder() {
        let faults = Faults {
            delay: (20, 300),
            ..Faults::none(0)
        };
        let sim = run("swaledale", faults);
        let arrived: Vec<u64> = sim
            .trace
            .iter()
            .filter(|l| l.contains(" from a: pong"))
            .filter_map(|l| l.split("message ").nth(1)?.split(' ').next())
            .filter_map(|n| n.parse().ok())
            .collect();
        let mut sorted = arrived.clone();
        sorted.sort();
        assert_eq!(arrived.len(), 20);
        assert_ne!(arrived, sorted, "some message overtook an earlier one");
    }

    #[test]
    fn a_cut_loses_messages_across_it() {
        let mut sim = Sim::new("swaledale", Faults::none(60));
        sim.add("a", Echo { pongs: 0 });
        sim.add("b", Echo { pongs: 0 });
        sim.cut(Cut {
            side: vec!["a".into()],
            from: 0,
            until: 100,
        });
        for at in [0, 200] {
            // b says "ping" to a at 0 ms (inside the cut) and 200 ms
            let ping = Event::Arrive {
                number: None,
                from: "b".into(),
                msg: "ping",
            };
            sim.push(at, "a", ping);
        }
        sim.run(1_000);
        assert!(sim.trace.iter().any(|l| l.ends_with("are cut off")));
        assert_eq!(sim.node("b").map(|n| n.pongs), Some(1));
    }

    #[test]
    fn a_crashed_node_takes_nothing() {
        let mut sim = Sim::new("swaledale", Faults::none(60));
        sim.add("a", Echo { pongs: 0 });
        sim.add("b", Echo { pongs: 0 });
        sim.crash_at(0, "b");
        sim.push(
            10,
            "a",
            Event::Arrive {
                number: None,
                from: "b".into(),
                msg: "ping",
            },
        );
        sim.run(1_000);
        assert!(sim.trace.iter().any(|l| l.ends_with("b is down")));
        assert_eq!(sim.node("b").map(|n| n.pongs), Some(0));
    }

    #[test]
    fn seeded_crashes_follow_the_rate() {
        let faults = Faults {
            crash: 100,
            crash_within: 500,
            ..Faults::none(60)
        };
        let sim = run("swaledale", faults);
        assert_eq!(sim.crashed.len(), 2);
        let none = run("swaledale", Faults::none(60));
        assert!(none.crashed.is_empty());
    }
    /// A node for the clock tests: it notes the time it is handed.
    struct Watch;

    impl Node for Watch {
        type Msg = &'static str;
        fn handle(
            &mut self,
            now: Millis,
            _: Input<&'static str>,
        ) -> Vec<Effect<&'static str>> {
            vec![Effect::Note(format!("handed {now}"))]
        }
        fn status(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn a_node_is_handed_its_own_till_reading() {
        let mut sim = Sim::new("swaledale", Faults::none(60));
        sim.add("a", Watch);
        sim.add("b", Watch);
        // a's till gains 50 ms an hour and was set right an hour before
        let fast = TillClock {
            start: 1_000,
            gain_per_hour: 50,
            set_at: -3_600_000,
        };
        sim.set_clock("a", fast);
        sim.run(0);
        assert!(sim.trace.contains(&"t=0.000 a        handed 1050".into()));
        assert!(sim.trace.contains(&"t=0.000 b        handed 0".into()));
    }

    #[test]
    fn setting_a_fast_till_right_moves_it_back() {
        let mut sim = Sim::new("swaledale", Faults::none(60));
        sim.add("a", Watch);
        let fast = TillClock {
            start: 38_460_000,
            gain_per_hour: 50,
            set_at: -7 * 24 * 3_600_000,
        };
        sim.set_clock("a", fast);
        sim.set_right_at(100, "a");
        sim.run(1_000);
        assert_eq!(sim.reading("a"), 38_460_100);
        let line = "t=0.100 sim      a's till set right: \
                    10:41:08.500 to 10:41:00.100";
        assert!(sim.trace.contains(&line.to_string()), "{:#?}", sim.trace);
    }
}
