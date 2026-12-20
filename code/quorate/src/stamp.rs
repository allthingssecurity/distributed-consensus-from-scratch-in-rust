//! Chapter 2: a node with clocks.
//!
//! `Stamped` wraps any node. It counts every event the node takes part
//! in, writes all three clocks (Lamport's, the vector and the hybrid) on
//! every message the node sends, and takes the clocks in from every message
//! another shop sent. It never changes what the node inside does.

use std::fmt;

use crate::clock::{Hlc, HlcStamp, Lamport, VectorClock, clock_time};
use crate::node::{Effect, Input, Millis, Node, NodeId};

/// Which clock the trace prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// the till's own reading
    Till,
    Lamport,
    Vector,
    Hlc,
}

impl Show {
    /// `--clock till|lamport|vector|hlc`
    pub fn from_name(name: &str) -> Option<Show> {
        match name {
            "till" => Some(Show::Till),
            "lamport" => Some(Show::Lamport),
            "vector" => Some(Show::Vector),
            "hlc" => Some(Show::Hlc),
            _ => None,
        }
    }
}

/// The clocks written on one message: each event's own values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub till: Millis,
    pub lamport: u64,
    pub vector: VectorClock,
    pub hlc: HlcStamp,
}

impl Stamp {
    /// The one clock the trace prints, in brackets.
    pub fn shown(&self, show: Show) -> String {
        match show {
            Show::Till => format!("[till {}]", clock_time(self.till)),
            Show::Lamport => format!("[lamport {}]", self.lamport),
            Show::Vector => self.vector.to_string(),
            Show::Hlc => format!("[hlc {}]", self.hlc),
        }
    }
}

/// A message with its stamp. A customer's words carry none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tagged<M> {
    pub msg: M,
    pub stamp: Option<Stamp>,
    pub show: Show,
}

impl<M> Tagged<M> {
    /// Words with no stamp: what a customer says at the counter.
    pub fn plain(msg: M) -> Tagged<M> {
        Tagged {
            msg,
            stamp: None,
            show: Show::Till,
        }
    }
}

impl<M: fmt::Display> fmt::Display for Tagged<M> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.msg)?;
        if let Some(stamp) = &self.stamp {
            write!(f, " {}", stamp.shown(self.show))?;
        }
        Ok(())
    }
}

/// A node `N` with three clocks around it.
pub struct Stamped<N: Node> {
    me: NodeId,
    inner: N,
    show: Show,
    lamport: Lamport,
    vector: VectorClock,
    hlc: Hlc,
}

impl<N: Node> Stamped<N> {
    /// `me` among `shops` (the vector's entries, in this order).
    pub fn new(me: &str, shops: &[&str], show: Show, inner: N) -> Self {
        Stamped {
            me: me.to_string(),
            inner,
            show,
            lamport: Lamport::default(),
            vector: VectorClock::new(shops),
            hlc: Hlc::default(),
        }
    }

    pub fn inner(&self) -> &N {
        &self.inner
    }

    /// The node sends something, to a shop or to a customer: one event.
    /// Every clock moves on, and the stamp records where each now stands.
    fn event(&mut self, pt: Millis) -> Stamp {
        self.vector.tick(&self.me);
        Stamp {
            till: pt,
            lamport: self.lamport.tick(),
            vector: self.vector.clone(),
            hlc: self.hlc.tick(pt),
        }
    }

    /// A message from another shop arrives: each clock's receive rule.
    /// The line for the trace shows the clock the run prints.
    fn receive(&mut self, pt: Millis, s: &Stamp) -> Option<String> {
        let was = self.lamport.time;
        self.lamport.receive(s.lamport);
        self.vector.receive(&self.me, &s.vector);
        self.hlc.receive(pt, s.hlc);
        let now = self.lamport.time;
        match self.show {
            Show::Till => None,
            Show::Lamport => {
                Some(format!("clock: max({was}, {}) + 1 = {now}", s.lamport))
            }
            Show::Vector => Some(format!("clock: {}", self.vector)),
            Show::Hlc => Some(format!(
                "clock: till {}; hlc {}",
                clock_time(pt),
                self.hlc.now
            )),
        }
    }
}

impl<N: Node> Node for Stamped<N> {
    type Msg = Tagged<N::Msg>;

    fn handle(
        &mut self,
        now: Millis,
        input: Input<Self::Msg>,
    ) -> Vec<Effect<Self::Msg>> {
        let mut out = Vec::new();
        let input = match input {
            Input::Message { from, msg } => {
                // a stamped message is another shop's: take its clocks in
                if let Some(stamp) = &msg.stamp
                    && let Some(note) = self.receive(now, stamp)
                {
                    out.push(Effect::Note(note));
                }
                Input::Message { from, msg: msg.msg }
            }
            Input::Start => Input::Start,
            Input::Timer(id) => Input::Timer(id),
        };
        for effect in self.inner.handle(now, input) {
            out.push(match effect {
                Effect::Send { to, msg } => {
                    let stamp = Some(self.event(now));
                    let show = self.show;
                    Effect::Send {
                        to,
                        msg: Tagged { msg, stamp, show },
                    }
                }
                Effect::SetTimer { id, after } => {
                    Effect::SetTimer { id, after }
                }
                Effect::Note(text) => Effect::Note(text),
                Effect::Persist { text, whole } => {
                    Effect::Persist { text, whole }
                }
            });
        }
        out
    }

    fn status(&self) -> String {
        self.inner.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::till::{Msg, Till, Unsure};

    const SHOPS: [&str; 3] = ["ruth", "tom", "alan"];

    fn stamp_of(effect: &Effect<Tagged<Msg>>) -> Stamp {
        match effect {
            Effect::Send {
                msg: Tagged { stamp: Some(s), .. },
                ..
            } => s.clone(),
            other => panic!("not a stamped send: {other:?}"),
        }
    }

    #[test]
    fn every_send_is_stamped_and_the_till_is_unchanged() {
        let till = Till::new("ruth", 1, 300, Unsure::TurnAway);
        let mut tom = Stamped::new("tom", &SHOPS, Show::Lamport, till);
        let buy = Input::Message {
            from: "customer".into(),
            msg: Tagged::plain(Msg::Buy),
        };
        let out = tom.handle(5, buy);
        // the till's own effects, in order: ask ruth, set the timer
        assert_eq!(out.len(), 2);
        let s = stamp_of(&out[0]);
        assert_eq!((s.lamport, s.till), (1, 5));
        assert_eq!(s.vector.to_string(), "[ruth 0, tom 1, alan 0]");
        assert_eq!(out[1], Effect::SetTimer { id: 1, after: 300 });
    }

    #[test]
    fn a_message_from_a_shop_moves_every_clock() {
        let till = Till::new("ruth", 1, 300, Unsure::TurnAway);
        let mut tom = Stamped::new("tom", &SHOPS, Show::Lamport, till);
        tom.handle(
            0,
            Input::Message {
                from: "customer".into(),
                msg: Tagged::plain(Msg::Buy),
            },
        );
        let mut v = VectorClock::new(&SHOPS);
        v.tick("ruth");
        v.tick("ruth");
        let stamp = Stamp {
            till: 8_460,
            lamport: 3,
            vector: v,
            hlc: HlcStamp { l: 8_460, c: 1 },
        };
        let left = Tagged {
            msg: Msg::Left(1),
            stamp: Some(stamp),
            show: Show::Lamport,
        };
        let out = tom.handle(
            120,
            Input::Message {
                from: "ruth".into(),
                msg: left,
            },
        );
        assert_eq!(out[0], Effect::Note("clock: max(1, 3) + 1 = 4".into()));
        // the sale to the customer is the next event, then "sold 1"
        let sale = stamp_of(&out[1]);
        assert_eq!(sale.lamport, 5);
        assert_eq!(sale.vector.to_string(), "[ruth 2, tom 3, alan 0]");
        assert_eq!(sale.hlc, HlcStamp { l: 8_460, c: 3 });
        assert_eq!(stamp_of(&out[2]).lamport, 6);
    }

    #[test]
    fn the_trace_shows_the_chosen_clock() {
        let mut v = VectorClock::new(&SHOPS);
        v.tick("tom");
        let s = Stamp {
            till: 38_455_800,
            lamport: 1,
            vector: v,
            hlc: HlcStamp {
                l: 38_455_800,
                c: 0,
            },
        };
        let shown = |show| {
            Tagged {
                msg: Msg::Ask,
                stamp: Some(s.clone()),
                show,
            }
            .to_string()
        };
        assert_eq!(shown(Show::Till), "any flour left? [till 10:40:55.800]");
        assert_eq!(shown(Show::Lamport), "any flour left? [lamport 1]");
        assert_eq!(
            shown(Show::Vector),
            "any flour left? [ruth 0, tom 1, alan 0]"
        );
        assert_eq!(shown(Show::Hlc), "any flour left? [hlc (10:40:55.800, 0)]");
        assert_eq!(
            Tagged::plain(Msg::Buy).to_string(),
            "a sack of flour, please"
        );
        assert_eq!(Show::from_name("vector"), Some(Show::Vector));
        assert_eq!(Show::from_name("sundial"), None);
    }
}
