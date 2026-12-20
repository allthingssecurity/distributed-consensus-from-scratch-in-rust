//! The Raft node of chapter 4: one shop's part in electing a book-keeper.
//!
//! A shop is a follower, a pre-candidate, a candidate or the leader. A
//! follower that hears nothing from a leader for its election timeout
//! stands: it raises its term, votes for itself and asks the others for
//! their votes. A majority of votes makes it the leader of that term,
//! and it sends a heartbeat every `heartbeat` milliseconds so nobody else
//! stands. The node is sans-I/O: it is handed its own stream of random
//! numbers when it is made (the driver seeds it), and it never reads a
//! clock or touches the network.

use std::collections::BTreeSet;

use super::{Index, Msg, Term};
use crate::node::{Effect, Input, Millis, Node, NodeId};
use crate::rng::Stream;

/// Where a shop stands in the election.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Follower,
    /// asking "would you vote for me?" before raising its term ([T] §9.6)
    PreCandidate,
    Candidate,
    Leader,
}

/// The two additions to plain Raft that keep elections going on a bad
/// network. Neither is a safety check: plain Raft (both off) elects at
/// most one leader a term without them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Liveness {
    /// [T] §9.6: ask first, raise the term only if a majority would vote
    pub prevote: bool,
    /// [T] §6.2: a leader that has not heard from a majority for an
    /// election timeout steps down (etcd's name: CheckQuorum)
    pub check_quorum: bool,
}

impl Liveness {
    pub const PLAIN: Liveness = Liveness {
        prevote: false,
        check_quorum: false,
    };
    pub const PREVOTE: Liveness = Liveness {
        prevote: true,
        check_quorum: false,
    };
    pub const BOTH: Liveness = Liveness {
        prevote: true,
        check_quorum: true,
    };

    /// "plain Raft", "PreVote", "PreVote and CheckQuorum"
    pub fn name(&self) -> &'static str {
        match (self.prevote, self.check_quorum) {
            (false, false) => "plain Raft",
            (true, false) => "PreVote",
            (false, true) => "CheckQuorum",
            (true, true) => "PreVote and CheckQuorum",
        }
    }
}

/// The node's timings, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// each election timeout is drawn from `election.0` to `election.1`
    pub election: (Millis, Millis),
    /// the leader sends a heartbeat this often
    pub heartbeat: Millis,
}

impl Timing {
    /// The Raft paper's example range, 150 to 300 ms ([P] §5.2), with a
    /// heartbeat every 50 ms.
    pub const PAPER: Timing = Timing {
        election: (150, 300),
        heartbeat: 50,
    };
    /// etcd's defaults: a 1 s election timeout, drawn from 1 to 2 s, and
    /// a heartbeat every 100 ms.
    pub const ETCD: Timing = Timing {
        election: (1000, 2000),
        heartbeat: 100,
    };
}

/// One shop's Raft node.
pub struct Raft {
    me: NodeId,
    peers: Vec<NodeId>,
    timing: Timing,
    liveness: Liveness,
    /// the driver's random numbers, for election timeouts
    rng: Stream,
    // [P] Fig. 2's persistent state: the term, the vote, the ledger
    current_term: Term,
    voted_for: Option<NodeId>,
    /// the ledger: the term of each line, line 1 first
    log: Vec<Term>,
    role: Role,
    leader: Option<NodeId>,
    /// votes (or pre-votes) this shop holds in its current election
    votes: BTreeSet<NodeId>,
    /// when this shop last heard from a leader of its term
    heard_leader: Option<Millis>,
    /// CheckQuorum: the shops that answered since the last check
    answered: BTreeSet<NodeId>,
    /// the numbers of the timers that count; any other timer is old
    election_timer: u64,
    heartbeat_timer: u64,
    check_timer: u64,
    timers: u64,
}

impl Raft {
    /// `me` among `all` the shops, with the driver's random `rng`.
    pub fn new(
        me: &str,
        all: &[NodeId],
        timing: Timing,
        liveness: Liveness,
        rng: Stream,
    ) -> Raft {
        Raft {
            me: me.to_string(),
            peers: all.iter().filter(|n| *n != me).cloned().collect(),
            timing,
            liveness,
            rng,
            current_term: 0,
            voted_for: None,
            log: Vec::new(),
            role: Role::Follower,
            leader: None,
            votes: BTreeSet::new(),
            heard_leader: None,
            answered: BTreeSet::new(),
            election_timer: 0,
            heartbeat_timer: 0,
            check_timer: 0,
            timers: 0,
        }
    }

    /// Start with a ledger whose lines were written in `terms`, in term
    /// `term` (a scenario's starting point: how lines get there is not
    /// this chapter's).
    pub fn with_ledger(mut self, terms: &[Term], term: Term) -> Raft {
        self.log = terms.to_vec();
        self.current_term = term;
        self
    }

    pub fn role(&self) -> Role {
        self.role
    }

    pub fn term(&self) -> Term {
        self.current_term
    }

    pub fn leader(&self) -> Option<&NodeId> {
        self.leader.as_ref()
    }

    /// A majority of all the shops: half, rounded down, plus one.
    fn majority(&self) -> usize {
        let shops = self.peers.len() + 1;
        shops / 2 + 1
    }

    /// The number and the term of the ledger's last line (0 and 0 when
    /// it is empty).
    fn last_line(&self) -> (Index, Term) {
        (
            self.log.len() as Index,
            self.log.last().copied().unwrap_or(0),
        )
    }

    /// [P] §5.4.1: a candidate's ledger is at least as up to date as
    /// ours if its last line has a later term, or the same term and at
    /// least as many lines.
    fn up_to_date(&self, last_log_index: Index, last_log_term: Term) -> bool {
        let (index, term) = self.last_line();
        last_log_term > term
            || (last_log_term == term && last_log_index >= index)
    }

    fn new_timer(&mut self) -> u64 {
        self.timers += 1;
        self.timers
    }

    /// Draw a fresh election timeout and start waiting for it; any
    /// election timer set before is now old and will be ignored.
    fn reset_election_timer(&mut self) -> (Millis, Effect<Msg>) {
        let (lo, hi) = self.timing.election;
        let after = self.rng.between(lo, hi);
        self.election_timer = self.new_timer();
        let id = self.election_timer;
        (after, Effect::SetTimer { id, after })
    }

    fn to_all(&self, msg: Msg) -> Vec<Effect<Msg>> {
        let to = |p: &NodeId| Effect::Send {
            to: p.clone(),
            msg: msg.clone(),
        };
        self.peers.iter().map(to).collect()
    }

    fn note(text: String) -> Effect<Msg> {
        Effect::Note(text)
    }
}

impl Raft {
    /// The election timer fired: nothing heard from a leader for `after`
    /// ms. Stand, or with PreVote ask first.
    fn timed_out(&mut self, now: Millis) -> Vec<Effect<Msg>> {
        let waited = now.saturating_sub(self.heard_leader.unwrap_or(0));
        if self.liveness.prevote {
            return self.pre_vote(waited);
        }
        self.stand(format!("heard no leader for {waited} ms"))
    }

    /// [P] Fig. 2, Candidates: raise the term, vote for yourself, reset
    /// the election timer, ask every other shop for its vote.
    fn stand(&mut self, why: String) -> Vec<Effect<Msg>> {
        self.current_term += 1;
        self.voted_for = Some(self.me.clone());
        self.role = Role::Candidate;
        self.leader = None;
        self.votes = BTreeSet::from([self.me.clone()]);
        let (index, term) = self.last_line();
        let ask = Msg::RequestVote {
            term: self.current_term,
            last_log_index: index,
            last_log_term: term,
        };
        let (after, timer) = self.reset_election_timer();
        let mut out = vec![Raft::note(format!(
            "{why}: candidate in term {}, votes for itself; \
             election timer {after} ms",
            self.current_term
        ))];
        out.extend(self.to_all(ask));
        out.push(timer);
        out.extend(self.count_votes());
        out
    }

    /// [T] §9.6: ask "would you vote for me in the next term?" without
    /// raising this shop's own term.
    fn pre_vote(&mut self, waited: Millis) -> Vec<Effect<Msg>> {
        self.role = Role::PreCandidate;
        self.leader = None;
        self.votes = BTreeSet::from([self.me.clone()]);
        let (index, term) = self.last_line();
        let next = self.current_term + 1;
        let ask = Msg::PreVote {
            term: next,
            last_log_index: index,
            last_log_term: term,
        };
        let (after, timer) = self.reset_election_timer();
        let mut out = vec![Raft::note(format!(
            "heard no leader for {waited} ms: pre-candidate for term {next}, \
             still in term {}; election timer {after} ms",
            self.current_term
        ))];
        out.extend(self.to_all(ask));
        out.push(timer);
        out.extend(self.count_votes());
        out
    }

    /// A majority of votes: the leader, or with PreVote, a candidate.
    fn count_votes(&mut self) -> Vec<Effect<Msg>> {
        if self.votes.len() < self.majority() {
            return vec![];
        }
        let from: Vec<&str> = self.votes.iter().map(String::as_str).collect();
        let from = from.join(", ");
        match self.role {
            Role::PreCandidate => {
                let why = format!("pre-votes from {from}");
                self.stand(why)
            }
            Role::Candidate => self.lead(from),
            _ => vec![],
        }
    }

    /// Won: heartbeats at once and then every `heartbeat` ms.
    fn lead(&mut self, from: String) -> Vec<Effect<Msg>> {
        self.role = Role::Leader;
        self.leader = Some(self.me.clone());
        self.election_timer = 0;
        let mut out = vec![Raft::note(format!(
            "leader in term {} with votes from {from}",
            self.current_term
        ))];
        out.extend(self.to_all(Msg::Heartbeat {
            term: self.current_term,
        }));
        self.heartbeat_timer = self.new_timer();
        out.push(Effect::SetTimer {
            id: self.heartbeat_timer,
            after: self.timing.heartbeat,
        });
        if self.liveness.check_quorum {
            out.push(self.start_check());
        }
        out
    }

    /// CheckQuorum: look again after the shortest election timeout.
    fn start_check(&mut self) -> Effect<Msg> {
        self.answered = BTreeSet::from([self.me.clone()]);
        self.check_timer = self.new_timer();
        Effect::SetTimer {
            id: self.check_timer,
            after: self.timing.election.0,
        }
    }

    /// [T] §6.2: "a leader in Raft steps down if an election timeout
    /// elapses without a successful round of heartbeats to a majority".
    fn check_quorum(&mut self) -> Vec<Effect<Msg>> {
        if self.answered.len() >= self.majority() {
            return vec![self.start_check()];
        }
        let heard = self.answered.len();
        let all = self.peers.len() + 1;
        let ms = self.timing.election.0;
        self.role = Role::Follower;
        self.leader = None;
        self.heartbeat_timer = 0;
        let (after, timer) = self.reset_election_timer();
        vec![
            Raft::note(format!(
                "steps down in term {}: heard from {heard} of {all} shops \
                 in {ms} ms; election timer {after} ms",
                self.current_term
            )),
            timer,
        ]
    }
}

impl Raft {
    /// [P] Fig. 2, All Servers: a message from a later term makes this
    /// shop a follower in that term, with no vote given yet.
    fn see_term(&mut self, term: Term) -> Vec<Effect<Msg>> {
        if term <= self.current_term {
            return vec![];
        }
        let was = self.role;
        let old = self.current_term;
        self.current_term = term;
        self.voted_for = None;
        self.role = Role::Follower;
        self.leader = None;
        self.heartbeat_timer = 0;
        self.check_timer = 0;
        let what = if was == Role::Leader {
            "steps down: follower"
        } else {
            "follower"
        };
        let mut out = vec![Raft::note(format!("term {old} -> {term}: {what}"))];
        if was == Role::Leader {
            out.push(self.reset_election_timer().1);
        }
        out
    }

    /// The vote rules of [P] Fig. 2, RequestVote, receiver implementation.
    fn request_vote(
        &mut self,
        from: &str,
        term: Term,
        last_log_index: Index,
        last_log_term: Term,
    ) -> Vec<Effect<Msg>> {
        let mut out = self.see_term(term);
        let refuse = |me: &Raft, why: String| {
            vec![
                Raft::note(format!("refused {from}'s vote: {why}")),
                Effect::Send {
                    to: from.to_string(),
                    msg: Msg::Vote {
                        term: me.current_term,
                        granted: false,
                    },
                },
            ]
        };
        // [P] Fig. 2, §5.1: reply false if term < currentTerm
        if term < self.current_term {
            let why = format!(
                "term {term} is older than its term {}",
                self.current_term
            );
            out.extend(refuse(self, why));
            return out;
        }
        // [P] Fig. 2, §5.2: one vote per term, kept in voted_for
        if let Some(other) = self.voted_for.as_ref().filter(|v| *v != from) {
            let why = format!("voted for {other} in term {term}");
            out.extend(refuse(self, why));
            return out;
        }
        // [P] §5.4.1: refuse a candidate whose ledger is behind ours
        if !self.up_to_date(last_log_index, last_log_term) {
            let (index, t) = self.last_line();
            let why = format!(
                "its last line ({index}, term {t}) is more up to date \
                 than {from}'s ({last_log_index}, term {last_log_term})"
            );
            out.extend(refuse(self, why));
            return out;
        }
        self.voted_for = Some(from.to_string());
        out.push(Raft::note(format!("votes for {from} in term {term}")));
        out.push(Effect::Send {
            to: from.to_string(),
            msg: Msg::Vote {
                term: self.current_term,
                granted: true,
            },
        });
        // [P] Fig. 2, Followers: granting a vote restarts the wait
        out.push(self.reset_election_timer().1);
        out
    }

    /// [T] §9.6: grant a pre-vote only if this shop has not heard from a
    /// leader within the shortest election timeout, and the asker's
    /// ledger is up to date. Nothing here changes this shop's state.
    fn pre_vote_asked(
        &mut self,
        now: Millis,
        from: &str,
        term: Term,
        last_log_index: Index,
        last_log_term: Term,
    ) -> Vec<Effect<Msg>> {
        let quiet = self.timing.election.0;
        let heard = self.heard_leader.map(|t| now.saturating_sub(t));
        let why = if term <= self.current_term {
            Some(format!(
                "term {term} is not after its term {}",
                self.current_term
            ))
        } else if self.role == Role::Leader {
            Some(format!("it is the leader in term {}", self.current_term))
        } else if let Some(ms) = heard.filter(|ms| *ms < quiet) {
            let leader = match &self.leader {
                Some(l) => l.clone(),
                None => "a leader".to_string(), // itself, until a moment ago
            };
            Some(format!("heard from {leader} {ms} ms ago"))
        } else if !self.up_to_date(last_log_index, last_log_term) {
            let (index, t) = self.last_line();
            Some(format!(
                "its last line ({index}, term {t}) is more up to date \
                 than {from}'s ({last_log_index}, term {last_log_term})"
            ))
        } else {
            None
        };
        let note = match &why {
            Some(why) => format!("refused {from}'s pre-vote: {why}"),
            None => format!("grants {from} a pre-vote for term {term}"),
        };
        vec![
            Raft::note(note),
            Effect::Send {
                to: from.to_string(),
                msg: Msg::PreVoteReply {
                    term,
                    granted: why.is_none(),
                },
            },
        ]
    }

    /// A heartbeat from the leader of `term`.
    fn heartbeat(
        &mut self,
        now: Millis,
        from: &str,
        term: Term,
    ) -> Vec<Effect<Msg>> {
        let mut out = self.see_term(term);
        if term == self.current_term {
            // [P] Fig. 2, Candidates: a leader of this term exists
            let new = self.leader.as_deref() != Some(from);
            self.role = Role::Follower;
            self.leader = Some(from.to_string());
            self.heard_leader = Some(now);
            if new {
                let note = format!("follows {from} in term {term}");
                out.push(Raft::note(note));
            }
            out.push(self.reset_election_timer().1);
        }
        // the reply carries this shop's term; an older leader learns
        // from it that a later term has begun
        out.push(Effect::Send {
            to: from.to_string(),
            msg: Msg::HeartbeatReply {
                term: self.current_term,
            },
        });
        out
    }
}

impl Node for Raft {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        let out = self.input(now, input);
        // a leader hears from a leader, itself, whenever it acts: once it
        // steps down, its wait for a leader counts from its last act
        if self.role == Role::Leader {
            self.heard_leader = Some(now);
        }
        out
    }

    fn status(&self) -> String {
        self.status_line()
    }
}

impl Raft {
    /// One input, whatever it is.
    fn input(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        match input {
            Input::Start => {
                let (after, timer) = self.reset_election_timer();
                let (index, term) = self.last_line();
                vec![
                    Raft::note(format!(
                        "follower in term {}, last line ({index}, term \
                         {term}); election timer {after} ms",
                        self.current_term
                    )),
                    timer,
                ]
            }
            Input::Timer(id) if id == self.election_timer => {
                self.timed_out(now)
            }
            Input::Timer(id) if id == self.heartbeat_timer => {
                let mut out = self.to_all(Msg::Heartbeat {
                    term: self.current_term,
                });
                self.heartbeat_timer = self.new_timer();
                out.push(Effect::SetTimer {
                    id: self.heartbeat_timer,
                    after: self.timing.heartbeat,
                });
                out
            }
            Input::Timer(id) if id == self.check_timer => self.check_quorum(),
            Input::Timer(_) => vec![], // an old timer
            Input::Message { from, msg } => self.message(now, &from, msg),
        }
    }

    fn status_line(&self) -> String {
        let role = match self.role {
            Role::Follower => "follower",
            Role::PreCandidate => "pre-candidate",
            Role::Candidate => "candidate",
            Role::Leader => "leader",
        };
        let mut s = format!("{role} in term {}", self.current_term);
        if let Some(l) = self.leader.as_ref().filter(|l| **l != self.me) {
            s += &format!(", leader {l}");
        }
        if let Some(v) = &self.voted_for {
            s += &format!(", voted for {v}");
        }
        if !self.log.is_empty() {
            let lines: Vec<String> =
                self.log.iter().map(|t| format!("t{t}")).collect();
            s += &format!("; ledger {}", lines.join(" "));
        }
        s
    }
}

impl Raft {
    fn message(
        &mut self,
        now: Millis,
        from: &str,
        msg: Msg,
    ) -> Vec<Effect<Msg>> {
        match msg {
            Msg::RequestVote {
                term,
                last_log_index,
                last_log_term,
            } => self.request_vote(from, term, last_log_index, last_log_term),
            Msg::Vote { term, granted } => {
                let mut out = self.see_term(term);
                let mine = term == self.current_term;
                if granted && mine && self.role == Role::Candidate {
                    self.votes.insert(from.to_string());
                    out.extend(self.count_votes());
                }
                out
            }
            Msg::PreVote {
                term,
                last_log_index,
                last_log_term,
            } => self.pre_vote_asked(
                now,
                from,
                term,
                last_log_index,
                last_log_term,
            ),
            Msg::PreVoteReply { term, granted } => {
                let mine = term == self.current_term + 1;
                if granted && mine && self.role == Role::PreCandidate {
                    self.votes.insert(from.to_string());
                    return self.count_votes();
                }
                vec![]
            }
            Msg::Heartbeat { term } => self.heartbeat(now, from, term),
            Msg::HeartbeatReply { term } => {
                let out = self.see_term(term);
                if self.role == Role::Leader && term == self.current_term {
                    self.answered.insert(from.to_string());
                }
                out
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shops() -> Vec<NodeId> {
        ["ruth", "tom", "alan"].map(String::from).to_vec()
    }

    fn node(me: &str, liveness: Liveness) -> Raft {
        let rng = Stream::new("test", me);
        Raft::new(me, &shops(), Timing::PAPER, liveness, rng)
    }

    fn sends(out: &[Effect<Msg>]) -> Vec<(String, Msg)> {
        out.iter()
            .filter_map(|e| match e {
                Effect::Send { to, msg } => Some((to.clone(), msg.clone())),
                _ => None,
            })
            .collect()
    }

    fn notes(out: &[Effect<Msg>]) -> Vec<String> {
        out.iter()
            .filter_map(|e| match e {
                Effect::Note(n) => Some(n.clone()),
                _ => None,
            })
            .collect()
    }

    fn ask(term: Term, index: Index, last: Term) -> Input<Msg> {
        Input::Message {
            from: "tom".into(),
            msg: Msg::RequestVote {
                term,
                last_log_index: index,
                last_log_term: last,
            },
        }
    }

    #[test]
    fn a_timeout_makes_a_candidate_and_one_vote_a_leader() {
        let mut ruth = node("ruth", Liveness::PLAIN);
        ruth.handle(0, Input::Start);
        let id = ruth.election_timer;
        let out = ruth.handle(200, Input::Timer(id));
        assert_eq!(ruth.role(), Role::Candidate);
        assert_eq!(ruth.term(), 1);
        assert_eq!(sends(&out).len(), 2);
        let vote = Msg::Vote {
            term: 1,
            granted: true,
        };
        let from = "alan".to_string();
        let out = ruth.handle(260, Input::Message { from, msg: vote });
        assert_eq!(ruth.role(), Role::Leader);
        assert_eq!(
            notes(&out),
            ["leader in term 1 with votes from alan, ruth"]
        );
    }

    #[test]
    fn refuses_a_vote_request_from_an_older_term() {
        let mut alan = node("alan", Liveness::PLAIN).with_ledger(&[], 2);
        let out = alan.handle(0, ask(1, 0, 0));
        assert_eq!(
            notes(&out),
            ["refused tom's vote: term 1 is older than its term 2"]
        );
        let reply = Msg::Vote {
            term: 2,
            granted: false,
        };
        assert_eq!(sends(&out), [("tom".to_string(), reply)]);
        assert_eq!(alan.term(), 2);
    }

    #[test]
    fn grants_one_vote_a_term() {
        let mut alan = node("alan", Liveness::PLAIN);
        let ruth = Msg::RequestVote {
            term: 1,
            last_log_index: 0,
            last_log_term: 0,
        };
        let from = "ruth".to_string();
        alan.handle(0, Input::Message { from, msg: ruth });
        let out = alan.handle(5, ask(1, 0, 0));
        assert_eq!(
            notes(&out),
            ["refused tom's vote: voted for ruth in term 1"]
        );
        // the same candidate asking again gets the same answer: yes
        let again = Msg::RequestVote {
            term: 1,
            last_log_index: 0,
            last_log_term: 0,
        };
        let from = "ruth".to_string();
        let out = alan.handle(6, Input::Message { from, msg: again });
        assert_eq!(notes(&out), ["votes for ruth in term 1"]);
    }

    #[test]
    fn refuses_a_candidate_whose_ledger_is_behind() {
        let mut alan = node("alan", Liveness::PLAIN).with_ledger(&[1, 1, 2], 2);
        // tom's last line is line 1, from term 1: older than alan's term 2
        let out = alan.handle(0, ask(5, 1, 1));
        assert_eq!(
            notes(&out),
            [
                "term 2 -> 5: follower",
                "refused tom's vote: its last line (3, term 2) is more up \
                 to date than tom's (1, term 1)"
            ]
        );
        assert_eq!(alan.term(), 5);
        assert_eq!(alan.voted_for, None);
        // same last term, fewer lines: still behind
        let mut alan = node("alan", Liveness::PLAIN).with_ledger(&[1, 1, 2], 2);
        assert!(!alan.up_to_date(2, 2));
        assert!(alan.up_to_date(3, 2));
        assert!(alan.up_to_date(1, 3));
        let out = alan.handle(0, ask(3, 4, 2));
        assert_eq!(notes(&out)[1], "votes for tom in term 3");
    }

    #[test]
    fn prevote_changes_no_term_and_refuses_while_a_leader_is_heard() {
        let mut alan = node("alan", Liveness::PREVOTE);
        let beat = Msg::Heartbeat { term: 1 };
        let from = "ruth".to_string();
        alan.handle(100, Input::Message { from, msg: beat });
        let pre = Msg::PreVote {
            term: 2,
            last_log_index: 0,
            last_log_term: 0,
        };
        let from = "tom".to_string();
        let msg = pre.clone();
        let out = alan.handle(140, Input::Message { from, msg });
        assert_eq!(
            notes(&out),
            ["refused tom's pre-vote: heard from ruth 40 ms ago"]
        );
        assert_eq!(alan.term(), 1);
        // 150 ms or more after the last heartbeat: granted
        let from = "tom".to_string();
        let out = alan.handle(250, Input::Message { from, msg: pre });
        assert_eq!(notes(&out), ["grants tom a pre-vote for term 2"]);
        assert_eq!(alan.term(), 1);
        assert_eq!(alan.voted_for, None);
    }

    #[test]
    fn check_quorum_steps_down_without_a_majority() {
        let mut ruth = node("ruth", Liveness::BOTH);
        ruth.handle(0, Input::Start);
        ruth.current_term = 1;
        ruth.role = Role::Candidate;
        ruth.votes = BTreeSet::from(["ruth".into(), "alan".into()]);
        ruth.count_votes();
        assert_eq!(ruth.role(), Role::Leader);
        let check = ruth.check_timer;
        let out = ruth.handle(150, Input::Timer(check));
        assert_eq!(ruth.role(), Role::Follower);
        assert!(
            notes(&out)[0]
                .starts_with("steps down in term 1: heard from 1 of 3")
        );
    }

    #[test]
    fn a_later_term_makes_a_leader_step_down() {
        let mut ruth = node("ruth", Liveness::PLAIN);
        ruth.role = Role::Leader;
        ruth.current_term = 1;
        let from = "tom".to_string();
        let msg = Msg::HeartbeatReply { term: 4 };
        let out = ruth.handle(0, Input::Message { from, msg });
        assert_eq!(notes(&out), ["term 1 -> 4: steps down: follower"]);
        assert_eq!(ruth.role(), Role::Follower);
    }
}
