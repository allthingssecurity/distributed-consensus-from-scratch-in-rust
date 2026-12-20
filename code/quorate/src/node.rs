//! The node trait: what every node in the book is, whatever it does.
//!
//! A node is a state machine that does no input or output of its own
//! (sans-I/O). It is handed one input at a time (a message, or a timer it
//! asked for), with the time it happened, and it hands back what it wants
//! done: messages to send, timers to set, notes for the trace. It never
//! touches the network, a file or a clock. The code around it, the driver,
//! does all of that: chapter 1's driver is the simulator (`sim.rs`).
//! Chapter 6 adds the disk: a node asks for words to be put on its disk
//! (`Effect::Persist`), and a driver that restarts a node hands it back
//! what its disk holds (`Node::restart`).

use std::fmt;

/// A node's name: "ruth", "tom", "alan". Anything that is not a node's
/// name (a "customer") is outside the network: the driver hands a message
/// for it straight to the person waiting.
pub type NodeId = String;

/// Time, in milliseconds. In the simulator it is pretend time: the
/// simulator's clock jumps from one event to the next.
pub type Millis = u64;

/// One thing that happens to a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input<M> {
    /// The node starts, at time 0.
    Start,
    /// A message arrives from another node or from a customer.
    Message { from: NodeId, msg: M },
    /// A timer the node set has fired: its number, as the node chose it.
    Timer(u64),
}

/// One thing a node asks its driver to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect<M> {
    /// Send `msg` to `to`. The driver decides when it arrives, or if.
    Send { to: NodeId, msg: M },
    /// Wake me with `Input::Timer(id)` after `after` milliseconds.
    SetTimer { id: u64, after: Millis },
    /// A line for the trace: what the node did, in its own words.
    Note(String),
    /// Chapter 6: put `text` on this node's disk, and wait until the disk
    /// says it is there (fsync), before carrying out any effect after
    /// this one. `whole` says the text replaces everything on the disk
    /// (after a snapshot); otherwise it is added at the end.
    Persist { text: String, whole: bool },
}

/// A node: one input in, its effects out. The same input in the same
/// state always gives the same effects, so a run can be replayed.
pub trait Node {
    /// The messages this kind of node sends and receives.
    type Msg: Clone + fmt::Display;

    /// Take one input that happened at time `now`; say what to do.
    fn handle(
        &mut self,
        now: Millis,
        input: Input<Self::Msg>,
    ) -> Vec<Effect<Self::Msg>>;

    /// One line on the node's state, printed at the end of a run.
    fn status(&self) -> String;

    /// Chapter 6: the node's process stopped and starts again. Everything
    /// it held only in memory is gone; `disk` is the text its `Persist`
    /// effects left there (empty if none). The driver hands it
    /// `Input::Start` next. Nodes before chapter 6 keep nothing on disk
    /// and cannot restart; an unreadable disk is refused, never guessed at.
    fn restart(&mut self, disk: &str) -> Result<(), String> {
        let _ = disk;
        Err("this kind of node cannot restart".into())
    }
}
