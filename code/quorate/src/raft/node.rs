//! The Raft node of chapters 4 and 5: one shop's part in electing a
//! book-keeper (chapter 4) and in keeping the ledger (chapter 5).
//!
//! A shop is a follower, a pre-candidate, a candidate or the leader. A
//! follower that hears nothing from a leader for its election timeout
//! stands: it raises its term, votes for itself and asks the others for
//! their votes. A majority of votes makes it the leader of that term,
//! and it sends a heartbeat every `heartbeat` milliseconds so nobody else
//! stands. The leader's heartbeats are AppendEntries messages: they carry
//! the ledger lines a follower lacks, and a line counts once a majority
//! holds it and a line of the leader's own term is among them. The node
//! is sans-I/O: it is handed its own stream of random numbers when it is
//! made (the driver seeds it), and it never reads a clock or touches the
//! network.

use std::collections::{BTreeMap, BTreeSet};

use super::kv::{self, Kv};
use super::{Cmd, Entry, Index, Msg, Term};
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

    /// The timing for the shop the leader should live at: its election
    /// timeouts are drawn from half the shortest to just below it, so it
    /// stands before any other shop has timed out (chapter 5).
    pub fn preferred(self) -> Timing {
        let lo = self.election.0;
        Timing {
            election: (lo / 2, lo.saturating_sub(1).max(lo / 2)),
            ..self
        }
    }
}

/// The most lines one AppendEntries carries, unless a scenario says.
pub const PER_APPEND: usize = 64;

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
    /// the ledger: line 1 first
    log: Vec<Entry>,
    // [P] Fig. 2's volatile state, on every shop
    /// the highest line known to be committed
    commit_index: Index,
    /// the highest line applied to the store
    last_applied: Index,
    // [P] Fig. 2's volatile state on leaders, reset at each election
    /// for each other shop, the next line to send it
    next_index: BTreeMap<NodeId, Index>,
    /// for each other shop, the highest line known to match the leader's
    match_index: BTreeMap<NodeId, Index>,
    /// the most lines one AppendEntries carries
    per_append: usize,
    /// the store the committed lines build
    store: BTreeMap<i64, i64>,
    /// customers waiting at this shop: (customer, request) -> since when
    waiting: BTreeMap<(NodeId, i64), Millis>,
    /// the last line the commit rule held back (its note is printed once)
    held_back: Index,
    /// for each other shop, when lines were last sent to it
    sent_at: BTreeMap<NodeId, Millis>,
    /// the time of the input being handled, as the driver gave it
    now: Millis,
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
            commit_index: 0,
            last_applied: 0,
            next_index: BTreeMap::new(),
            match_index: BTreeMap::new(),
            per_append: PER_APPEND,
            store: BTreeMap::new(),
            waiting: BTreeMap::new(),
            held_back: 0,
            sent_at: BTreeMap::new(),
            now: 0,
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
        let blank = |t: &Term| Entry {
            term: *t,
            cmd: None,
        };
        self.log = terms.iter().map(blank).collect();
        self.current_term = term;
        self
    }

    /// Start having voted for `shop` in the starting term.
    pub fn with_vote(mut self, shop: &str) -> Raft {
        self.voted_for = Some(shop.to_string());
        self
    }

    /// Send at most `lines` lines in one AppendEntries (etcd's
    /// MaxSizePerMsg counts bytes; quorate counts lines).
    pub fn with_per_append(mut self, lines: usize) -> Raft {
        self.per_append = lines.max(1);
        self
    }

    /// The term of each ledger line, line 1 first.
    pub fn log_terms(&self) -> Vec<Term> {
        self.log.iter().map(|e| e.term).collect()
    }

    pub fn commit_index(&self) -> Index {
        self.commit_index
    }

    /// The leader's match_index for `shop` (0 if it has none).
    pub fn match_of(&self, shop: &str) -> Index {
        self.match_index.get(shop).copied().unwrap_or(0)
    }

    /// This shop's copy of `key`, as the lines it has applied left it.
    pub fn value(&self, key: i64) -> Option<i64> {
        self.store.get(&key).copied()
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
        let last = self.log.len() as Index;
        (last, self.term_at(last))
    }

    /// The term of line `i` (0 for line 0, before the first, and for a
    /// line this shop does not have).
    fn term_at(&self, i: Index) -> Term {
        match i {
            0 => 0,
            _ => self.log.get(i as usize - 1).map_or(0, |e| e.term),
        }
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

    /// Won: a blank line of the new term, sent at once with any lines a
    /// shop lacks, then a heartbeat every `heartbeat` ms.
    fn lead(&mut self, from: String) -> Vec<Effect<Msg>> {
        self.role = Role::Leader;
        self.leader = Some(self.me.clone());
        self.election_timer = 0;
        let mut out = vec![Raft::note(format!(
            "leader in term {} with votes from {from}",
            self.current_term
        ))];
        // [P] Fig. 2, State: nextIndex starts at the leader's last line
        // + 1, matchIndex at 0
        let (last, _) = self.last_line();
        for p in &self.peers {
            self.next_index.insert(p.clone(), last + 1);
            self.match_index.insert(p.clone(), 0);
        }
        self.held_back = 0;
        // [P] §8: "each leader commit[s] a blank no-op entry into the log
        // at the start of its term"
        self.log.push(Entry {
            term: self.current_term,
            cmd: None,
        });
        out.push(Raft::note(format!(
            "writes line {}: a blank line for term {}",
            last + 1,
            self.current_term
        )));
        self.sent_at.clear();
        out.extend(self.append_all(false));
        out.extend(self.advance_commit());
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
}

impl Node for Raft {
    type Msg = Msg;

    fn handle(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        self.now = now;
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
                let mut out = self.append_all(true);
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
        if self.log.len() > 8 {
            let (n, t) = self.last_line();
            s += &format!("; ledger of {n} lines, the last from term {t}");
        } else if !self.log.is_empty() {
            let lines: Vec<String> =
                self.log.iter().map(|e| e.to_string()).collect();
            s += &format!("; ledger {}", lines.join(" "));
        }
        if self.commit_index > 0 {
            s += &format!("; commit {}", self.commit_index);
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
            Msg::AppendEntries {
                term,
                prev_log_index,
                prev_log_term,
                entries,
                leader_commit,
            } => {
                let prev = (prev_log_index, prev_log_term);
                self.append_entries(
                    now,
                    from,
                    term,
                    prev,
                    entries,
                    leader_commit,
                )
            }
            Msg::AppendReply {
                term,
                success,
                match_index,
            } => self.append_reply(now, from, term, success, match_index),
            Msg::Kv(req) => self.customer(now, from, req),
            Msg::Forward { client, req } => {
                self.forwarded(now, from, client, req)
            }
            Msg::Answer { client, reply } => self.answer(now, client, reply),
        }
    }
}

impl Raft {
    /// The AppendEntries for `shop`: the lines from its next_index on
    /// (at most `per_append` of them), and the line just before them. A
    /// heartbeat (`beat`) carries lines only if the last lines sent to
    /// the shop went one shortest election timeout ago or more, with no
    /// answer since: a resend, in case they were lost.
    fn append_to(&mut self, shop: &str, beat: bool) -> Effect<Msg> {
        let (last, _) = self.last_line();
        let next = self.next_index.get(shop).copied().unwrap_or(last + 1);
        let prev = next - 1;
        let mut upto = (last as usize).min(prev as usize + self.per_append);
        let sent = self.sent_at.get(shop).copied();
        let waited =
            sent.is_none_or(|t| self.now - t >= self.timing.election.0);
        if beat && !waited {
            upto = prev as usize; // a heartbeat with no lines
        }
        if upto > prev as usize {
            self.sent_at.insert(shop.to_string(), self.now);
        }
        Effect::Send {
            to: shop.to_string(),
            msg: Msg::AppendEntries {
                term: self.current_term,
                prev_log_index: prev,
                prev_log_term: self.term_at(prev),
                entries: self.log[prev as usize..upto].to_vec(),
                leader_commit: self.commit_index,
            },
        }
    }

    fn append_all(&mut self, beat: bool) -> Vec<Effect<Msg>> {
        let peers = self.peers.clone();
        peers.iter().map(|p| self.append_to(p, beat)).collect()
    }

    fn reply(
        &self,
        to: &str,
        success: bool,
        match_index: Index,
    ) -> Effect<Msg> {
        Effect::Send {
            to: to.to_string(),
            msg: Msg::AppendReply {
                term: self.current_term,
                success,
                match_index,
            },
        }
    }

    /// [P] Fig. 2, AppendEntries RPC, receiver implementation.
    fn append_entries(
        &mut self,
        now: Millis,
        from: &str,
        term: Term,
        (prev_log_index, prev_log_term): (Index, Term),
        entries: Vec<Entry>,
        leader_commit: Index,
    ) -> Vec<Effect<Msg>> {
        let mut out = self.see_term(term);
        // 1. [P] Fig. 2, §5.1: reply false if term < currentTerm
        if term < self.current_term {
            out.push(Raft::note(format!(
                "refused {from}'s append: term {term} is older than its \
                 term {}",
                self.current_term
            )));
            out.push(self.reply(from, false, 0));
            return out;
        }
        // a leader of this term exists: follow it ([P] Fig. 2, Candidates)
        let new = self.leader.as_deref() != Some(from);
        self.role = Role::Follower;
        self.leader = Some(from.to_string());
        self.heard_leader = Some(now);
        if new {
            out.push(Raft::note(format!("follows {from} in term {term}")));
        }
        out.push(self.reset_election_timer().1);
        // 2. [P] Fig. 2, §5.3: reply false if the log doesn't contain an
        // entry at prevLogIndex whose term matches prevLogTerm
        let (last, _) = self.last_line();
        if prev_log_index > last {
            out.push(Raft::note(format!(
                "refused {from}'s append: it has no line {prev_log_index}"
            )));
            out.push(self.reply(from, false, last));
            return out;
        }
        let mine = self.term_at(prev_log_index);
        if mine != prev_log_term {
            out.push(Raft::note(format!(
                "refused {from}'s append: its line {prev_log_index} is from \
                 term {mine}, not term {prev_log_term}"
            )));
            out.push(self.reply(from, false, prev_log_index - 1));
            return out;
        }
        // 3. [P] Fig. 2: if an existing entry conflicts with a new one
        // (same index but different terms), delete the existing entry
        // and all that follow it. 4. Append any new entries not already
        // in the log.
        let mut index = prev_log_index;
        let mut added = Vec::new();
        for e in entries {
            index += 1;
            let have = self.term_at(index);
            if have == e.term {
                continue; // already here: a late or repeated message
            }
            if index <= self.log.len() as Index {
                let gone: Vec<String> = self.log[index as usize - 1..]
                    .iter()
                    .map(|e| e.to_string())
                    .collect();
                let to = self.log.len();
                let which = match index as usize == to {
                    true => format!("line {index}"),
                    false => format!("lines {index} to {to}"),
                };
                out.push(Raft::note(format!(
                    "removes {which} ({}): line {index} conflicts with \
                     {from}'s, from term {}",
                    gone.join(" "),
                    e.term
                )));
                self.log.truncate(index as usize - 1);
            }
            added.push(format!("{index} ({e})"));
            self.log.push(e);
        }
        if !added.is_empty() {
            let s = if added.len() == 1 { "" } else { "s" };
            let lines = added.join(", ");
            out.push(Raft::note(format!("writes line{s} {lines}")));
        }
        // 5. [P] Fig. 2: if leaderCommit > commitIndex, set commitIndex =
        // min(leaderCommit, index of last new entry)
        if leader_commit > self.commit_index {
            let upto = leader_commit.min(index);
            if upto > self.commit_index {
                self.commit_index = upto;
            }
        }
        out.extend(self.apply(now));
        out.push(self.reply(from, true, index));
        out
    }

    /// A shop's answer to the leader's AppendEntries.
    fn append_reply(
        &mut self,
        now: Millis,
        from: &str,
        term: Term,
        success: bool,
        match_index: Index,
    ) -> Vec<Effect<Msg>> {
        let mut out = self.see_term(term);
        if self.role != Role::Leader || term != self.current_term {
            return out;
        }
        self.answered.insert(from.to_string()); // CheckQuorum
        let (last, _) = self.last_line();
        let had = self.match_of(from);
        let next = self.next_index.get(from).copied().unwrap_or(last + 1);
        if success {
            let m = had.max(match_index);
            self.match_index.insert(from.to_string(), m);
            if m >= last {
                self.sent_at.remove(from); // nothing left unanswered
            }
            self.next_index.insert(from.to_string(), next.max(m + 1));
            out.extend(self.advance_commit());
            out.extend(self.apply(now));
            if m > had && m < last {
                out.push(self.append_to(from, false)); // more to send
            }
        } else {
            // [P] Fig. 2, Leaders: "If AppendEntries fails because of log
            // inconsistency: decrement nextIndex and retry"; the reply says
            // how far back to go
            let back = next.min(match_index + 1).max(had + 1);
            if back < next {
                self.next_index.insert(from.to_string(), back);
                out.push(Raft::note(format!(
                    "next_index for {from}: {next} -> {back}"
                )));
                out.push(self.append_to(from, false));
            }
        }
        out
    }

    /// [P] Fig. 2, Leaders: "If there exists an N such that N >
    /// commitIndex, a majority of matchIndex[i] ≥ N, and log[N].term ==
    /// currentTerm: set commitIndex = N (§5.3, §5.4)."
    fn advance_commit(&mut self) -> Vec<Effect<Msg>> {
        let (last, _) = self.last_line();
        let mut held: Vec<Index> = self.match_index.values().copied().collect();
        held.push(last); // the leader holds every line it has written
        held.sort_unstable_by(|a, b| b.cmp(a));
        // the line that a majority of shops holds
        let n = held[self.majority() - 1];
        if n <= self.commit_index {
            return vec![];
        }
        let mut on: Vec<&str> = vec![&self.me];
        for (shop, m) in &self.match_index {
            if *m >= n {
                on.push(shop);
            }
        }
        let on = on.join(", ");
        // [P] §5.4.2: count copies only for a line of the leader's own term
        if self.term_at(n) != self.current_term {
            if n == self.held_back {
                return vec![];
            }
            self.held_back = n;
            return vec![Raft::note(format!(
                "line {n} is on {on}, but it is from term {}, not term {}: \
                 the commit index stays {}",
                self.term_at(n),
                self.current_term,
                self.commit_index
            ))];
        }
        let was = self.commit_index;
        self.commit_index = n;
        vec![Raft::note(format!(
            "commit index {was} -> {n}: line {n}, from term {}, is on {on}",
            self.current_term
        ))]
    }

    /// [P] Fig. 2, All Servers: apply each committed line, in order. The
    /// leader that wrote a customer's line answers the customer, through
    /// the shop they asked at.
    fn apply(&mut self, now: Millis) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        while self.last_applied < self.commit_index {
            self.last_applied += 1;
            let e = &self.log[self.last_applied as usize - 1];
            let Some(cmd) = e.cmd.clone() else {
                continue; // a blank line changes nothing
            };
            let mine = self.role == Role::Leader && e.term == self.current_term;
            let Some(reply) = kv::apply(&mut self.store, &cmd.req) else {
                continue;
            };
            if !mine {
                continue;
            }
            if cmd.at == self.me {
                out.extend(self.answer(now, cmd.client, reply));
            } else {
                out.push(Effect::Send {
                    to: cmd.at,
                    msg: Msg::Answer {
                        client: cmd.client,
                        reply,
                    },
                });
            }
        }
        out
    }

    /// A customer's request: the leader writes it as a line; a follower
    /// passes it on to the leader it knows; with no leader known, the
    /// customer is told at once that nothing was done.
    fn customer(
        &mut self,
        now: Millis,
        from: &str,
        req: Kv,
    ) -> Vec<Effect<Msg>> {
        let Some(id) = kv::request_id(&req) else {
            return vec![]; // an answer, which only a shop sends
        };
        self.waiting.insert((from.to_string(), id), now);
        let client = from.to_string();
        if self.role == Role::Leader {
            let at = self.me.clone();
            return self.propose(Cmd { client, at, req });
        }
        match self.leader.clone() {
            Some(leader) => vec![Effect::Send {
                to: leader,
                msg: Msg::Forward { client, req },
            }],
            None => self.answer(now, client, kv::unavailable(id)),
        }
    }

    /// A request a follower passed on: write it if this shop leads.
    fn forwarded(
        &mut self,
        _now: Millis,
        from: &str,
        client: NodeId,
        req: Kv,
    ) -> Vec<Effect<Msg>> {
        if self.role == Role::Leader {
            let at = from.to_string();
            return self.propose(Cmd { client, at, req });
        }
        // no longer the leader: nothing was written, so say so
        let Some(id) = kv::request_id(&req) else {
            return vec![];
        };
        vec![Effect::Send {
            to: from.to_string(),
            msg: Msg::Answer {
                client,
                reply: kv::unavailable(id),
            },
        }]
    }

    /// The leader writes a customer's request as its next line and sends
    /// it to every shop at once.
    fn propose(&mut self, cmd: Cmd) -> Vec<Effect<Msg>> {
        self.log.push(Entry {
            term: self.current_term,
            cmd: Some(cmd),
        });
        let mut out = self.append_all(false);
        out.extend(self.advance_commit()); // a shop on its own commits now
        out
    }

    /// An answer for a customer waiting at this shop.
    fn answer(
        &mut self,
        now: Millis,
        client: NodeId,
        reply: Kv,
    ) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        if let Some(id) = kv::answers(&reply)
            && let Some(since) = self.waiting.remove(&(client.clone(), id))
        {
            let waited = now.saturating_sub(since);
            out.push(Raft::note(format!(
                "answers {client}'s request {id} after {waited} ms"
            )));
        }
        out.push(Effect::Send {
            to: client,
            msg: Msg::Kv(reply),
        });
        out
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
            [
                "leader in term 1 with votes from alan, ruth",
                "writes line 1: a blank line for term 1"
            ]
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
        let beat = Msg::AppendEntries {
            term: 1,
            prev_log_index: 0,
            prev_log_term: 0,
            entries: vec![],
            leader_commit: 0,
        };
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
        let msg = Msg::AppendReply {
            term: 4,
            success: false,
            match_index: 0,
        };
        let out = ruth.handle(0, Input::Message { from, msg });
        assert_eq!(notes(&out), ["term 1 -> 4: steps down: follower"]);
        assert_eq!(ruth.role(), Role::Follower);
    }
}
