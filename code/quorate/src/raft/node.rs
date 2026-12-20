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
//!
//! Chapter 6: every change to the term, the vote or the ledger becomes a
//! record (wal.rs), and `handle` puts the input's records first among its
//! effects, as one `Effect::Persist`: the driver has them on disk before
//! any message goes out. A restarted shop reads them back (`restart`).
//! A shop may take a snapshot every so many applied lines, and the leader
//! sends it to a shop that needs lines it has thrown away. A line can name
//! the shops: each shop goes by the latest such line in its ledger,
//! committed or not, and the leader writes one change at a time, and none
//! before a line of its own term is committed ([T] §4.1; raft-dev, 2015).
//!
//! Chapter 7: four ways for the leader to answer a read (`Reads`). As a
//! ledger line (chapters 5 and 6); alone, from its own copy (the shortcut,
//! which a replaced leader gets wrong); by ReadIndex ([T] §6.4: note the
//! commit index, confirm it still leads with one round of heartbeats,
//! answer once it has applied that far); or under a lease, as LeaseGuard
//! keeps one (Davis, Demirbas and Deng, SIGMOD 2026): the leader answers
//! alone while its newest committed line of its own term is younger than
//! the lease less the drift, and a new leader commits nothing until the
//! last line of an earlier term it holds is older than the lease plus the
//! drift. Each line's age is counted from when this shop wrote it, on this
//! shop's own clock.

use std::collections::{BTreeMap, BTreeSet};

use super::kv::{self, Kv};
use super::wal::{self, Snap};
use super::{Change, Cmd, Entry, Index, Msg, Shops, Term};
use crate::node::{Effect, Input, Millis, Node, NodeId};
use crate::rng::Stream;
use crate::sim::secs;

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

/// Chapter 7: how the leader answers a customer's read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    /// chapters 5 and 6: a read is a ledger line, like a write
    Ledger,
    /// the shortcut: the leader answers at once from its own copy
    Alone,
    /// [T] §6.4, ReadIndex: one round of heartbeats, then its own copy
    Index,
    /// LeaseGuard: alone while the lease lasts, else by ReadIndex.
    /// `lease`: how long a line keeps its leader's lease; `drift`: the
    /// most any shop's clock may gain or lose over one lease
    Lease { lease: Millis, drift: Millis },
}

impl Reads {
    /// "ledger reads", "alone", "ReadIndex", "a 1000 ms lease, drift 10 ms"
    pub fn name(&self) -> String {
        match self {
            Reads::Ledger => "reads as ledger lines".into(),
            Reads::Alone => "reads answered alone".into(),
            Reads::Index => "ReadIndex reads".into(),
            Reads::Lease { lease, drift } => {
                format!("lease reads (lease {lease} ms, drift {drift} ms)")
            }
        }
    }
}

/// Chapter 7: a read the leader holds until it may answer it.
#[derive(Clone, Debug)]
struct HeldRead {
    client: NodeId,
    /// the shop the customer is at
    at: NodeId,
    id: i64,
    key: i64,
    /// the commit index when the round started ([T] §6.4 step 2)
    index: Index,
    /// the round of heartbeats that must come back; 0: none started yet,
    /// as no line of the leader's term is committed
    round: u64,
}

/// One shop's Raft node.
pub struct Raft {
    me: NodeId,
    /// the shops it was made with, before any line named them
    initial: Shops,
    /// chapter 6: the shops as the latest line that names them says (or
    /// the snapshot, or `initial`), and that line's number (0: not a line)
    shops: Shops,
    shops_at: Index,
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
    // chapter 6
    /// the stock-take sheet: the ledger holds the lines after `snap.index`
    snap: Snap,
    /// take a snapshot once this many lines are applied since the last
    snapshot_every: Option<u64>,
    /// this input's records for the disk, not yet handed to the driver
    pending: Vec<String>,
    /// the whole disk is to be written again (after a snapshot)
    rewrite: bool,
    /// what the disk gave back, for the note when the shop starts again
    restarted: Option<String>,
    /// a change to the shops waiting for its line to commit: (line, who
    /// asked, what it says)
    changing: Option<(Index, NodeId, String)>,
    // chapter 7
    reads: Reads,
    /// the latest round of read checks; every AppendEntries carries it
    round: u64,
    /// the latest round each shop has answered, in this term
    acked: BTreeMap<NodeId, u64>,
    /// reads waiting for their round (ReadIndex)
    held_reads: Vec<HeldRead>,
    /// when this shop wrote each line from the commit index on, on its
    /// own clock (LeaseGuard measures a line's age from it)
    arrived: BTreeMap<Index, Millis>,
    /// when the shop started (or restarted): a line read from the disk
    /// counts as written then
    since: Millis,
    /// the line whose old lease last held the commit index back (its
    /// note is printed once), and the timer that looks again
    lease_held: Index,
    lease_timer: u64,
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
            initial: Shops::of(all),
            shops: Shops::of(all),
            shops_at: 0,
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
            snap: Snap::default(),
            snapshot_every: None,
            pending: Vec::new(),
            rewrite: false,
            restarted: None,
            changing: None,
            reads: Reads::Ledger,
            round: 0,
            acked: BTreeMap::new(),
            held_reads: Vec::new(),
            arrived: BTreeMap::new(),
            since: 0,
            lease_held: 0,
            lease_timer: 0,
        }
    }

    /// Chapter 7: answer reads this way (the default: ledger lines).
    pub fn with_reads(mut self, reads: Reads) -> Raft {
        self.reads = reads;
        self
    }

    /// Start with a ledger whose lines were written in `terms`, in term
    /// `term` (a scenario's starting point: how lines get there is not
    /// this chapter's).
    pub fn with_ledger(mut self, terms: &[Term], term: Term) -> Raft {
        self.current_term = term;
        self.pending.push(wal::term(term));
        for t in terms {
            self.write(Entry::blank(*t));
        }
        self
    }

    /// Chapter 6: start with these lines (a scenario's starting point).
    pub fn with_lines(mut self, lines: &[Entry], term: Term) -> Raft {
        self.current_term = term;
        self.pending.push(wal::term(term));
        for e in lines {
            self.write(e.clone());
        }
        self
    }

    /// Start having voted for `shop` in the starting term.
    pub fn with_vote(mut self, shop: &str) -> Raft {
        self.voted_for = Some(shop.to_string());
        self.pending.push(wal::vote(self.voted_for.as_ref()));
        self
    }

    /// Chapter 6: knowing that lines up to `index` are committed (a
    /// scenario's starting point; the store is built from them).
    pub fn with_commit(mut self, index: Index) -> Raft {
        self.commit_index = index.min(self.last_index());
        let _ = self.apply(0);
        self
    }

    /// Chapter 6: take a snapshot each time `lines` more lines have been
    /// applied (etcd's --snapshot-count, which is 10,000 by default).
    pub fn with_snapshots(mut self, lines: u64) -> Raft {
        self.snapshot_every = Some(lines.max(1));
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

    /// The shops this shop goes by now (chapter 6).
    pub fn shops(&self) -> &Shops {
        &self.shops
    }

    /// The last line its snapshot covers (0: none taken).
    pub fn snapshot_index(&self) -> Index {
        self.snap.index
    }

    /// The number of the ledger's last line, snapshot included.
    pub fn last_index(&self) -> Index {
        self.snap.index + self.log.len() as Index
    }

    /// Line `i`, if the ledger holds it (not if a snapshot covers it).
    pub fn line(&self, i: Index) -> Option<&Entry> {
        match i > self.snap.index {
            true => self.log.get((i - self.snap.index - 1) as usize),
            false => None,
        }
    }

    /// A majority of the voters: half, rounded down, plus one.
    fn majority(&self) -> usize {
        self.shops.majority()
    }

    /// The other shops that vote.
    fn other_voters(&self) -> Vec<NodeId> {
        let me = &self.me;
        self.shops
            .voters
            .iter()
            .filter(|s| *s != me)
            .cloned()
            .collect()
    }

    /// Every other shop the leader sends lines to: voters and learners.
    fn others(&self) -> Vec<NodeId> {
        let me = &self.me;
        self.shops
            .everyone()
            .filter(|s| *s != me)
            .cloned()
            .collect()
    }

    /// How many of `shops` vote.
    fn voting<'a>(&self, shops: impl Iterator<Item = &'a NodeId>) -> usize {
        shops.filter(|s| self.shops.votes(s)).count()
    }

    /// The number and the term of the ledger's last line (0 and 0 when
    /// it is empty).
    fn last_line(&self) -> (Index, Term) {
        let last = self.last_index();
        (last, self.term_at(last))
    }

    /// The term of line `i` (0 for line 0, before the first, and for a
    /// line this shop does not have). A snapshot's last line keeps its
    /// term; the lines before it are gone.
    fn term_at(&self, i: Index) -> Term {
        match i {
            0 => 0,
            _ if i == self.snap.index => self.snap.term,
            _ => self.line(i).map_or(0, |e| e.term),
        }
    }

    /// Chapter 6: add a line at the end of the ledger, and its record.
    fn write(&mut self, e: Entry) -> Index {
        let index = self.last_index() + 1;
        self.pending.push(wal::line(index, &e));
        self.arrived.insert(index, self.now);
        let names = e.shops.is_some();
        self.log.push(e);
        if names {
            self.reconfigure();
        }
        index
    }

    /// Chapter 6: remove line `from` and every line after it.
    fn remove_from(&mut self, from: Index) {
        self.pending.push(wal::remove(from));
        self.log.truncate((from - self.snap.index - 1) as usize);
        self.arrived.split_off(&from);
        if self.shops_at >= from {
            self.reconfigure();
        }
    }

    /// The shops as of line `upto`: the latest line at or before it that
    /// names them, else the snapshot's, else the shops it was made with.
    fn shops_as_of(&self, upto: Index) -> (Shops, Index) {
        let mut i = upto.min(self.last_index());
        while i > self.snap.index {
            if let Some(s) = self.line(i).and_then(|e| e.shops.as_ref()) {
                return (s.clone(), i);
            }
            i -= 1;
        }
        let s = self.snap.shops.clone().unwrap_or(self.initial.clone());
        (s, 0)
    }

    /// [T] §4.1: "a server always uses the latest configuration in its
    /// log, regardless of whether the entry is committed".
    fn reconfigure(&mut self) {
        let (shops, at) = self.shops_as_of(self.last_index());
        self.shops = shops;
        self.shops_at = at;
    }

    /// [P] §5.4.1: a candidate's ledger is at least as up to date as
    /// ours if its last line has a later term, or the same term and at
    /// least as many lines.
    fn up_to_date(&self, last_log_index: Index, last_log_term: Term) -> bool {
        let (index, term) = self.last_line();
        last_log_term > term
            || (last_log_term == term && last_log_index >= index)
    }

    /// Become a follower in this term. Chapter 6: a leader that hears
    /// another leader of its own term (possible only if a shop voted
    /// twice, as in `forgot-vote`) stops its heartbeats too.
    fn follow(&mut self) {
        if self.role == Role::Leader {
            self.heartbeat_timer = 0;
            self.check_timer = 0;
        }
        self.role = Role::Follower;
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

    /// The same message to every other shop that votes.
    fn to_all(&self, msg: Msg) -> Vec<Effect<Msg>> {
        let to = |p: NodeId| Effect::Send {
            to: p,
            msg: msg.clone(),
        };
        self.other_voters().into_iter().map(to).collect()
    }

    fn note(text: String) -> Effect<Msg> {
        Effect::Note(text)
    }
}

impl Raft {
    /// The election timer fired: nothing heard from a leader for `after`
    /// ms. Stand, or with PreVote ask first.
    fn timed_out(&mut self, now: Millis) -> Vec<Effect<Msg>> {
        // chapter 6: a learner, or a shop the ledger no longer names,
        // never stands; it waits to be sent lines
        if !self.shops.votes(&self.me) {
            return vec![self.reset_election_timer().1];
        }
        // from the last leader heard, or from the start (or restart)
        let waited =
            now.saturating_sub(self.heard_leader.unwrap_or(self.since));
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
        self.pending.push(wal::term(self.current_term));
        self.pending.push(wal::vote(self.voted_for.as_ref()));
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
        if self.voting(self.votes.iter()) < self.majority() {
            return vec![];
        }
        let from: Vec<&str> = self
            .votes
            .iter()
            .filter(|v| self.shops.votes(v))
            .map(String::as_str)
            .collect();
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
        for p in self.others() {
            self.next_index.insert(p.clone(), last + 1);
            self.match_index.insert(p, 0);
        }
        self.held_back = 0;
        self.lease_held = 0;
        self.acked.clear();
        // [P] §8: "each leader commit[s] a blank no-op entry into the log
        // at the start of its term"
        self.write(Entry::blank(self.current_term));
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
        let heard = self.voting(self.answered.iter());
        if heard >= self.majority() {
            return vec![self.start_check()];
        }
        let all = self.shops.voters.len();
        let ms = self.timing.election.0;
        self.role = Role::Follower;
        self.leader = None;
        self.heartbeat_timer = 0;
        let (after, timer) = self.reset_election_timer();
        let mut out = vec![
            Raft::note(format!(
                "steps down in term {}: heard from {heard} of {all} shops \
                 in {ms} ms; election timer {after} ms",
                self.current_term
            )),
            timer,
        ];
        out.extend(self.drop_reads("it stepped down"));
        out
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
        self.pending.push(wal::term(term));
        self.pending.push(wal::vote(None));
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
            out.extend(self.drop_reads(&format!("term {term} has begun")));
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
        self.pending.push(wal::vote(self.voted_for.as_ref()));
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
        // chapter 8: a refusal carries this shop's own term, as etcd's
        // does (raft.go, Step): a pre-candidate behind in terms learns the
        // term it must pass. Before chapter 8 it carried the asked term,
        // and two shops could refuse each other for ever (the PreVote gap)
        let term = match why {
            None => term,
            Some(_) => self.current_term,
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
        let mut out = self.input(now, input);
        // a leader hears from a leader, itself, whenever it acts: once it
        // steps down, its wait for a leader counts from its last act
        if self.role == Role::Leader {
            self.heard_leader = Some(now);
        }
        // chapter 6: write before reply. The records go first, so the
        // driver has them on disk before any message below goes out
        let records = std::mem::take(&mut self.pending);
        if self.rewrite {
            self.rewrite = false;
            let text = self.disk_text();
            out.insert(0, Effect::Persist { text, whole: true });
        } else if !records.is_empty() {
            let text = records.join("\n") + "\n";
            out.insert(0, Effect::Persist { text, whole: false });
        }
        out
    }

    fn status(&self) -> String {
        self.status_line()
    }

    /// Chapter 6: the process starts again. Memory is gone: the role, the
    /// leader, the commit index, the store, the customers waiting. What
    /// the disk held comes back: the term, the vote, the snapshot and the
    /// ledger ([P] Fig. 2's persistent state).
    fn restart(&mut self, disk: &str) -> Result<(), String> {
        let saved = wal::read(disk)?;
        let rng = self.rng.clone();
        let mut fresh = Raft::new(
            &self.me,
            &self.initial.voters,
            self.timing,
            self.liveness,
            rng,
        );
        fresh.timers = self.timers; // a timer set before the crash is old
        fresh.per_append = self.per_append;
        fresh.snapshot_every = self.snapshot_every;
        fresh.reads = self.reads;
        fresh.round = self.round;
        fresh.current_term = saved.term;
        fresh.voted_for = saved.vote.clone();
        fresh.store = saved.snap.store.clone();
        fresh.commit_index = saved.snap.index;
        fresh.last_applied = saved.snap.index;
        fresh.snap = saved.snap.clone();
        fresh.log = saved.lines.clone();
        fresh.reconfigure();
        let mut said = vec![format!("term {}", saved.term)];
        said.push(match &saved.vote {
            Some(v) => format!("voted for {v}"),
            None => "no vote".to_string(),
        });
        if saved.snap.index > 0 {
            said.push(format!("a snapshot of lines 1 to {}", saved.snap.index));
        }
        let (last, t) = fresh.last_line();
        said.push(match last - saved.snap.index {
            0 => "no lines after it".to_string(),
            _ => format!(
                "lines {} to {last}, the last from term {t}",
                saved.snap.index + 1
            ),
        });
        if saved.torn {
            said.push(
                "its last record cut short by the crash, left out".into(),
            );
        }
        let read = match saved.records {
            0 => "restarts with nothing on its disk".to_string(),
            n => format!("restarts from {n} records on its disk"),
        };
        fresh.restarted = Some(format!("{read}: {}", said.join(", ")));
        *self = fresh;
        Ok(())
    }
}

impl Raft {
    /// One input, whatever it is.
    fn input(&mut self, now: Millis, input: Input<Msg>) -> Vec<Effect<Msg>> {
        match input {
            Input::Start if self.restarted.is_some() => {
                self.since = now;
                let (after, timer) = self.reset_election_timer();
                let said = self.restarted.take().unwrap_or_default();
                let note = format!("{said}; election timer {after} ms");
                vec![Raft::note(note), timer]
            }
            Input::Start => {
                self.since = now;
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
            Input::Timer(id) if id == self.lease_timer => {
                let mut out = self.advance_commit();
                out.extend(self.apply(now));
                out.extend(self.release_reads(now));
                out
            }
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
        if self.shops != self.initial {
            s += &format!("; shops {}", self.shops);
        }
        if self.snap.index > 0 {
            let (n, t) = self.last_line();
            s += &format!(
                "; snapshot to line {}, ledger to line {n} (term {t})",
                self.snap.index
            );
        } else if self.log.len() > 8 {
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
                // chapter 8: a refusal from a later term is a message from
                // a later term ([P] Fig. 2, All Servers): take that term
                if !granted {
                    return self.see_term(term);
                }
                let mine = term == self.current_term + 1;
                if mine && self.role == Role::PreCandidate {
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
                round,
            } => {
                let prev = (prev_log_index, prev_log_term);
                self.append_entries(
                    now,
                    from,
                    term,
                    prev,
                    entries,
                    (leader_commit, round),
                )
            }
            Msg::AppendReply {
                term,
                success,
                match_index,
                round,
            } => {
                let mut out =
                    self.append_reply(now, from, term, success, match_index);
                out.extend(self.read_reply(now, from, term, round));
                out
            }
            Msg::Kv(req) => self.customer(now, from, req),
            Msg::Forward { client, req } => {
                self.forwarded(now, from, client, req)
            }
            Msg::Answer { client, reply } => self.answer(now, client, reply),
            Msg::InstallSnapshot {
                term,
                last_included_index,
                last_included_term,
                store,
                shops,
            } => {
                let snap = Snap {
                    index: last_included_index,
                    term: last_included_term,
                    store,
                    shops: Some(shops),
                };
                self.install_snapshot(now, from, term, snap)
            }
            Msg::Change(c) => self.change(from, c),
            Msg::ChangeReply { .. } => vec![], // only for whoever asked
        }
    }
}

impl Raft {
    /// The AppendEntries for `shop`: the lines from its next_index on
    /// (at most `per_append` of them), and the line just before them. A
    /// heartbeat (`beat`) carries lines only if the last lines sent to
    /// the shop went one shortest election timeout ago or more, with no
    /// answer since: a resend, in case they were lost.
    fn append_to(&mut self, shop: &str, beat: bool) -> Option<Effect<Msg>> {
        let (last, _) = self.last_line();
        let next = self.next_index.get(shop).copied().unwrap_or(last + 1);
        let sent = self.sent_at.get(shop).copied();
        let waited =
            sent.is_none_or(|t| self.now - t >= self.timing.election.0);
        // chapter 6: the shop needs a line the snapshot has thrown away,
        // so it gets the snapshot instead ([P] §7): the whole store, so
        // at most once a shortest election timeout until it answers
        if next <= self.snap.index {
            if !waited {
                return None;
            }
            self.sent_at.insert(shop.to_string(), self.now);
            return Some(Effect::Send {
                to: shop.to_string(),
                msg: Msg::InstallSnapshot {
                    term: self.current_term,
                    last_included_index: self.snap.index,
                    last_included_term: self.snap.term,
                    store: self.snap.store.clone(),
                    shops: self
                        .snap
                        .shops
                        .clone()
                        .unwrap_or(self.initial.clone()),
                },
            });
        }
        let prev = (next - 1).max(self.snap.index);
        let mut upto = last.min(prev + self.per_append as Index);
        if beat && !waited {
            upto = prev; // a heartbeat with no lines
        }
        if upto > prev {
            self.sent_at.insert(shop.to_string(), self.now);
        }
        let from = (prev - self.snap.index) as usize;
        let to = (upto - self.snap.index) as usize;
        Some(Effect::Send {
            to: shop.to_string(),
            msg: Msg::AppendEntries {
                term: self.current_term,
                prev_log_index: prev,
                prev_log_term: self.term_at(prev),
                entries: self.log[from..to].to_vec(),
                leader_commit: self.commit_index,
                round: self.round,
            },
        })
    }

    fn append_all(&mut self, beat: bool) -> Vec<Effect<Msg>> {
        let others = self.others();
        others
            .iter()
            .filter_map(|p| self.append_to(p, beat))
            .collect()
    }

    /// The answer to an AppendEntries of read round `round` (chapter 7;
    /// 0 for an InstallSnapshot, which carries none).
    fn reply(
        &self,
        to: &str,
        success: bool,
        match_index: Index,
        round: u64,
    ) -> Effect<Msg> {
        Effect::Send {
            to: to.to_string(),
            msg: Msg::AppendReply {
                term: self.current_term,
                success,
                match_index,
                round,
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
        (leader_commit, round): (Index, u64),
    ) -> Vec<Effect<Msg>> {
        let mut out = self.see_term(term);
        // 1. [P] Fig. 2, §5.1: reply false if term < currentTerm
        if term < self.current_term {
            out.push(Raft::note(format!(
                "refused {from}'s append: term {term} is older than its \
                 term {}",
                self.current_term
            )));
            out.push(self.reply(from, false, 0, round));
            return out;
        }
        // a leader of this term exists: follow it ([P] Fig. 2, Candidates)
        let new = self.leader.as_deref() != Some(from);
        if self.role == Role::Leader {
            let why = format!("{from} leads term {term}");
            out.extend(self.drop_reads(&why));
        }
        self.follow();
        self.leader = Some(from.to_string());
        self.heard_leader = Some(now);
        if new {
            out.push(Raft::note(format!("follows {from} in term {term}")));
        }
        out.push(self.reset_election_timer().1);
        // chapter 6: lines a snapshot already covers are committed, and so
        // the same on every shop: skip them
        let (mut prev_log_index, mut prev_log_term) =
            (prev_log_index, prev_log_term);
        let mut entries = entries;
        if prev_log_index < self.snap.index {
            let covered = (self.snap.index - prev_log_index) as usize;
            entries.drain(..covered.min(entries.len()));
            prev_log_index = self.snap.index;
            prev_log_term = self.snap.term;
        }
        // 2. [P] Fig. 2, §5.3: reply false if the log doesn't contain an
        // entry at prevLogIndex whose term matches prevLogTerm
        let (last, _) = self.last_line();
        if prev_log_index > last {
            out.push(Raft::note(format!(
                "refused {from}'s append: it has no line {prev_log_index}"
            )));
            out.push(self.reply(from, false, last, round));
            return out;
        }
        let mine = self.term_at(prev_log_index);
        if mine != prev_log_term {
            out.push(Raft::note(format!(
                "refused {from}'s append: its line {prev_log_index} is from \
                 term {mine}, not term {prev_log_term}"
            )));
            out.push(self.reply(from, false, prev_log_index - 1, round));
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
            if index <= self.last_index() {
                let at = (index - self.snap.index - 1) as usize;
                let gone: Vec<String> =
                    self.log[at..].iter().map(|e| e.to_string()).collect();
                let to = self.last_index();
                let which = match index == to {
                    true => format!("line {index}"),
                    false => format!("lines {index} to {to}"),
                };
                out.push(Raft::note(format!(
                    "removes {which} ({}): line {index} conflicts with \
                     {from}'s, from term {}",
                    gone.join(" "),
                    e.term
                )));
                self.remove_from(index);
            }
            added.push(format!("{index} ({e})"));
            self.write(e);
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
        out.push(self.reply(from, true, index, round));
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
                out.extend(self.append_to(from, false)); // more to send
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
                out.extend(self.append_to(from, false));
            }
        }
        out
    }

    /// [P] Fig. 2, Leaders: "If there exists an N such that N >
    /// commitIndex, a majority of matchIndex[i] ≥ N, and log[N].term ==
    /// currentTerm: set commitIndex = N (§5.3, §5.4)."
    fn advance_commit(&mut self) -> Vec<Effect<Msg>> {
        let (last, _) = self.last_line();
        // chapter 6: only the voters' copies count
        let mut held: Vec<Index> = self
            .other_voters()
            .iter()
            .map(|s| self.match_of(s))
            .collect();
        if self.shops.votes(&self.me) {
            held.push(last); // the leader holds every line it has written
        }
        held.sort_unstable_by(|a, b| b.cmp(a));
        // the line that a majority of shops holds
        let Some(&n) = held.get(self.majority() - 1) else {
            return vec![];
        };
        if n <= self.commit_index {
            return vec![];
        }
        let mut on: Vec<&str> = vec![&self.me];
        for (shop, m) in &self.match_index {
            if *m >= n && self.shops.votes(shop) {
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
        // chapter 7, LeaseGuard: not while an earlier leader's lease may
        // still be running
        if let Some((p, until)) = self.old_lease()
            && self.now < until
        {
            return self.hold_for_lease(n, &on, p, until);
        }
        let was = self.commit_index;
        self.commit_index = n;
        let mut out = vec![Raft::note(format!(
            "commit index {was} -> {n}: line {n}, from term {}, is on {on}",
            self.current_term
        ))];
        // chapter 6: a change to the shops is done once its line commits
        if let Some((at, who, what)) = self.changing.clone()
            && at <= n
        {
            self.changing = None;
            let says = format!("{what} (line {at})");
            out.push(Raft::note(format!("change done: {says}")));
            out.push(Effect::Send {
                to: who,
                msg: Msg::ChangeReply { done: true, says },
            });
        }
        out
    }

    /// [P] Fig. 2, All Servers: apply each committed line, in order. The
    /// leader that wrote a customer's line answers the customer, through
    /// the shop they asked at.
    fn apply(&mut self, now: Millis) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        while self.last_applied < self.commit_index {
            self.last_applied += 1;
            let Some(e) = self.line(self.last_applied) else {
                continue; // covered by a snapshot: already in the store
            };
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
            out.extend(self.reply_to(now, cmd.client, cmd.at, reply));
        }
        // chapter 7: a line's age matters from the commit index on
        self.arrived = self.arrived.split_off(&self.commit_index);
        out.extend(self.compact());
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
            if matches!(req, Kv::Read { .. }) && self.reads != Reads::Ledger {
                return self.read(now, client, at, req); // chapter 7
            }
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
        now: Millis,
        from: &str,
        client: NodeId,
        req: Kv,
    ) -> Vec<Effect<Msg>> {
        if self.role == Role::Leader {
            let at = from.to_string();
            if matches!(req, Kv::Read { .. }) && self.reads != Reads::Ledger {
                return self.read(now, client, at, req); // chapter 7
            }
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
        self.write(Entry {
            term: self.current_term,
            cmd: Some(cmd),
            shops: None,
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

/// Chapter 7: reads.
impl Raft {
    /// An answer for a customer at shop `at`: given here, or sent there.
    fn reply_to(
        &mut self,
        now: Millis,
        client: NodeId,
        at: NodeId,
        reply: Kv,
    ) -> Vec<Effect<Msg>> {
        if at == self.me {
            return self.answer(now, client, reply);
        }
        vec![Effect::Send {
            to: at,
            msg: Msg::Answer { client, reply },
        }]
    }

    /// The leader's answer to a read, from its own copy.
    fn read_copy(&mut self, id: i64, key: i64) -> Kv {
        let read = Kv::Read { id, key };
        kv::apply(&mut self.store, &read).unwrap_or(kv::unavailable(id))
    }

    /// A customer's read at the leader, answered as `self.reads` says.
    fn read(
        &mut self,
        now: Millis,
        client: NodeId,
        at: NodeId,
        req: Kv,
    ) -> Vec<Effect<Msg>> {
        let Kv::Read { id, key } = req else {
            return vec![];
        };
        let mut out = Vec::new();
        match self.reads {
            Reads::Alone => {
                out.push(Raft::note(format!(
                    "reads key {key} for {client}'s request {id} from its \
                     own copy"
                )));
                let reply = self.read_copy(id, key);
                out.extend(self.reply_to(now, client, at, reply));
                return out;
            }
            Reads::Lease { lease, .. } => match self.lease_until() {
                Some(until) if now < until => {
                    out.push(Raft::note(format!(
                        "reads key {key} for {client}'s request {id} \
                         alone: t={} by its clock, its lease runs to t={}",
                        secs(now),
                        secs(until)
                    )));
                    let reply = self.read_copy(id, key);
                    out.extend(self.reply_to(now, client, at, reply));
                    // more than half the lease used: a blank line renews it
                    if until.saturating_sub(now) < lease / 2 {
                        out.extend(self.renew());
                    }
                    return out;
                }
                Some(until) => {
                    out.push(Raft::note(format!(
                        "t={} by its clock: its lease ran out at t={}, so \
                         request {id} goes by ReadIndex",
                        secs(now),
                        secs(until)
                    )));
                    out.extend(self.renew());
                }
                None => {}
            },
            Reads::Index | Reads::Ledger => {}
        }
        let held = HeldRead {
            client,
            at,
            id,
            key,
            index: self.commit_index,
            round: 0,
        };
        self.held_reads.push(held);
        // [T] §6.4 step 1: a line of its own term committed first
        if self.term_at(self.commit_index) != self.current_term {
            out.push(Raft::note(format!(
                "holds request {id}: no line of term {} is committed yet",
                self.current_term
            )));
            return out;
        }
        out.extend(self.release_reads(now));
        out
    }

    /// LeaseGuard: the leader's lease runs to its newest committed line
    /// of its own term's time, plus the lease, less the drift. None: not
    /// the leader, no lease reads, or no line of its term committed.
    fn lease_until(&self) -> Option<Millis> {
        let Reads::Lease { lease, drift } = self.reads else {
            return None;
        };
        let ok = self.role == Role::Leader
            && self.term_at(self.commit_index) == self.current_term;
        let at = self.arrival(self.commit_index);
        ok.then(|| (at + lease).saturating_sub(drift))
    }

    /// When this shop wrote line `i`, on its own clock (a line from its
    /// disk: when it started).
    fn arrival(&self, i: Index) -> Millis {
        self.arrived.get(&i).copied().unwrap_or(self.since)
    }

    /// LeaseGuard: the last line from an earlier term this leader holds,
    /// and when that line's lease is surely over: its time, plus the
    /// lease, plus the drift. None once a line of this term is committed
    /// (the wait is over), or without lease reads.
    fn old_lease(&self) -> Option<(Index, Millis)> {
        let Reads::Lease { lease, drift } = self.reads else {
            return None;
        };
        if self.term_at(self.commit_index) == self.current_term {
            return None;
        }
        let mut p = self.last_index();
        while p > self.snap.index && self.term_at(p) == self.current_term {
            p -= 1;
        }
        (p > 0).then(|| (p, self.arrival(p) + lease + drift))
    }

    /// The commit index waits for an old lease to run out: say so once,
    /// and look again when it has.
    fn hold_for_lease(
        &mut self,
        n: Index,
        on: &str,
        p: Index,
        until: Millis,
    ) -> Vec<Effect<Msg>> {
        if self.lease_held == p {
            return vec![];
        }
        self.lease_held = p;
        self.lease_timer = self.new_timer();
        vec![
            Raft::note(format!(
                "line {n} is on {on}, but line {p}, from term {}, came at \
                 t={}: its leader's lease may run to t={}; the commit \
                 index stays {}",
                self.term_at(p),
                secs(self.arrival(p)),
                secs(until),
                self.commit_index
            )),
            Effect::SetTimer {
                id: self.lease_timer,
                after: until - self.now,
            },
        ]
    }

    /// LeaseGuard ([LG] §5.1): with nothing waiting to commit, write a
    /// blank line; once it commits, the lease runs from it.
    fn renew(&mut self) -> Vec<Effect<Msg>> {
        if self.role != Role::Leader || self.last_index() > self.commit_index {
            return vec![];
        }
        let n = self.write(Entry::blank(self.current_term));
        let mut out = vec![Raft::note(format!(
            "renews its lease: writes line {n}, a blank line"
        ))];
        out.extend(self.append_all(false));
        out.extend(self.advance_commit());
        out
    }

    /// A shop's answer carries the read round it answers: it still takes
    /// this leader as its leader, so the round is confirmed by it.
    fn read_reply(
        &mut self,
        now: Millis,
        from: &str,
        term: Term,
        round: u64,
    ) -> Vec<Effect<Msg>> {
        if self.role != Role::Leader || term != self.current_term {
            return vec![];
        }
        let had = self.acked.get(from).copied().unwrap_or(0);
        self.acked.insert(from.to_string(), had.max(round));
        // also after a commit: reads held for a line of this term
        self.release_reads(now)
    }

    /// [T] §6.4 steps 2 to 5: start a round for the reads that have none,
    /// and answer every read whose round a majority has confirmed.
    fn release_reads(&mut self, now: Millis) -> Vec<Effect<Msg>> {
        let mut out = Vec::new();
        if self.role != Role::Leader || self.held_reads.is_empty() {
            return out;
        }
        let own = self.term_at(self.commit_index) == self.current_term;
        if own && self.held_reads.iter().any(|h| h.round == 0) {
            self.round += 1;
            let mut ids = Vec::new();
            for h in self.held_reads.iter_mut().filter(|h| h.round == 0) {
                h.round = self.round;
                h.index = self.commit_index;
                ids.push(h.id.to_string());
            }
            let s = if ids.len() == 1 { "" } else { "s" };
            out.push(Raft::note(format!(
                "request{s} {}: read index {}; heartbeat round {}",
                ids.join(", "),
                self.commit_index,
                self.round
            )));
            out.extend(self.append_all(true));
        }
        // the round a majority has answered (the leader answers its own)
        let mut rounds: Vec<u64> = self
            .other_voters()
            .iter()
            .map(|s| self.acked.get(s).copied().unwrap_or(0))
            .collect();
        if self.shops.votes(&self.me) {
            rounds.push(u64::MAX);
        }
        rounds.sort_unstable_by(|a, b| b.cmp(a));
        let done = rounds.get(self.majority() - 1).copied().unwrap_or(0);
        let ready = |h: &HeldRead| {
            h.round > 0 && h.round <= done && h.index <= self.last_applied
        };
        let (go, keep): (Vec<HeldRead>, Vec<HeldRead>) =
            self.held_reads.drain(..).partition(ready);
        self.held_reads = keep;
        for h in go {
            out.push(Raft::note(format!(
                "round {} confirmed by a majority, applied to line {}: \
                 reads key {} for request {}",
                h.round, self.last_applied, h.key, h.id
            )));
            let reply = self.read_copy(h.id, h.key);
            out.extend(self.reply_to(now, h.client, h.at, reply));
        }
        out
    }

    /// No longer the leader: every read it holds is refused, unread.
    fn drop_reads(&mut self, why: &str) -> Vec<Effect<Msg>> {
        let held = std::mem::take(&mut self.held_reads);
        let mut out = Vec::new();
        for h in held {
            out.push(Raft::note(format!(
                "refused request {}: {why}, so it may not be the leader; \
                 nothing was read",
                h.id
            )));
            let now = self.now;
            let no = kv::unavailable(h.id);
            out.extend(self.reply_to(now, h.client, h.at, no));
        }
        out
    }
}

impl Raft {
    /// Chapter 6, the stock-take: once `snapshot_every` lines have been
    /// applied since the last snapshot, keep the store as of the last
    /// applied line and throw away the lines up to it ([P] §7).
    fn compact(&mut self) -> Vec<Effect<Msg>> {
        let Some(every) = self.snapshot_every else {
            return vec![];
        };
        if self.last_applied < self.snap.index + every {
            return vec![];
        }
        let upto = self.last_applied;
        let first = self.snap.index + 1;
        let (shops, _) = self.shops_as_of(upto);
        self.snap = Snap {
            index: upto,
            term: self.term_at(upto),
            store: self.store.clone(),
            shops: Some(shops),
        };
        self.log.drain(..(upto + 1 - first) as usize);
        self.reconfigure();
        self.rewrite = true;
        vec![Raft::note(format!(
            "snapshot at line {upto} (term {}), {} key(s); lines {first} to \
             {upto} thrown away",
            self.snap.term,
            self.store.len()
        ))]
    }

    /// The whole disk, written again after a snapshot: the snapshot, the
    /// term, the vote and the lines after the snapshot.
    fn disk_text(&self) -> String {
        let mut records = Vec::new();
        if self.snap.index > 0 {
            records.push(wal::snapshot(&self.snap));
        }
        records.push(wal::term(self.current_term));
        records.push(wal::vote(self.voted_for.as_ref()));
        for (k, e) in self.log.iter().enumerate() {
            records.push(wal::line(self.snap.index + 1 + k as Index, e));
        }
        records.join("\n") + "\n"
    }

    /// [P] Fig. 13, InstallSnapshot RPC, receiver implementation, sent
    /// whole (steps 2 to 5, the pieces, are not needed).
    fn install_snapshot(
        &mut self,
        now: Millis,
        from: &str,
        term: Term,
        snap: Snap,
    ) -> Vec<Effect<Msg>> {
        let mut out = self.see_term(term);
        // 1. reply immediately if term < currentTerm
        if term < self.current_term {
            out.push(Raft::note(format!(
                "refused {from}'s snapshot: term {term} is older than its \
                 term {}",
                self.current_term
            )));
            out.push(self.reply(from, false, 0, 0));
            return out;
        }
        if self.leader.as_deref() != Some(from) {
            out.push(Raft::note(format!("follows {from} in term {term}")));
        }
        if self.role == Role::Leader {
            let why = format!("{from} leads term {term}");
            out.extend(self.drop_reads(&why));
        }
        self.follow();
        self.leader = Some(from.to_string());
        self.heard_leader = Some(now);
        out.push(self.reset_election_timer().1);
        let index = snap.index;
        if index <= self.snap.index || index <= self.commit_index {
            // it has these lines already, committed
            out.push(self.reply(from, true, index.max(self.snap.index), 0));
            return out;
        }
        // 6. if an existing line has the same index and term as the
        // snapshot's last included line, keep the lines after it; 7.
        // otherwise throw the whole ledger away
        let keeps =
            self.term_at(index) == snap.term && index <= self.last_index();
        let kept = match keeps {
            true => self.log.split_off((index - self.snap.index) as usize),
            false => Vec::new(),
        };
        let what = match kept.len() {
            0 => "its ledger now starts after it".to_string(),
            n => format!("keeps its {n} line(s) after it"),
        };
        out.push(Raft::note(format!(
            "installs {from}'s snapshot: lines 1 to {index} (term {}), {} \
             key(s); {what}",
            snap.term,
            snap.store.len()
        )));
        // 8. reset the state machine from the snapshot, with its shops
        self.store = snap.store.clone();
        self.log = kept;
        self.snap = snap;
        self.commit_index = self.commit_index.max(index);
        self.last_applied = index;
        self.reconfigure();
        self.rewrite = true;
        self.arrived.insert(index, now); // chapter 7: its age starts now
        out.push(self.reply(from, true, index, 0));
        out
    }

    /// Chapter 6: a change to the shops, asked of this shop. Only the
    /// leader writes it, as a line naming the new shops, and only if two
    /// rules allow it ([T] §4.1: one server at a time; raft-dev, 10 July
    /// 2015: "a leader may not append a new configuration entry until it
    /// has committed an entry from its current term").
    fn change(&mut self, from: &str, c: Change) -> Vec<Effect<Msg>> {
        let what = c.to_string();
        let refuse = |why: String| {
            vec![
                Raft::note(format!("refused \"{what}\": {why}")),
                Effect::Send {
                    to: from.to_string(),
                    msg: Msg::ChangeReply {
                        done: false,
                        says: format!("{what}: {why}"),
                    },
                },
            ]
        };
        if self.role != Role::Leader {
            let who = match &self.leader {
                Some(l) => format!("; ask {l}"),
                None => String::new(),
            };
            return refuse(format!("it is not the leader{who}"));
        }
        // the 2015 rule: a line of this term committed first
        if self.term_at(self.commit_index) != self.current_term {
            return refuse(format!(
                "no line of term {} is committed yet",
                self.current_term
            ));
        }
        // one change at a time
        if self.shops_at > self.commit_index {
            return refuse(format!(
                "the change at line {} is not committed yet",
                self.shops_at
            ));
        }
        let mut next = self.shops.clone();
        match &c {
            Change::Join(s) if self.shops.votes(s) || self.shops.learns(s) => {
                return refuse(format!("{s} is already a shop"));
            }
            Change::Join(s) => next.learners.push(s.clone()),
            Change::Promote(s) if !self.shops.learns(s) => {
                return refuse(format!("{s} is not a learner"));
            }
            Change::Promote(s) if self.match_of(s) < self.commit_index => {
                return refuse(format!(
                    "{s} holds lines to {}, the committed lines go to {}: \
                     not caught up",
                    self.match_of(s),
                    self.commit_index
                ));
            }
            Change::Promote(s) => {
                next.learners.retain(|l| l != s);
                next.voters.push(s.clone());
            }
            Change::Leave(s) if *s == self.me => {
                return refuse("the leader cannot remove itself".into());
            }
            Change::Leave(s)
                if !self.shops.votes(s) && !self.shops.learns(s) =>
            {
                return refuse(format!("{s} is not a shop"));
            }
            Change::Leave(s) => {
                next.voters.retain(|v| v != s);
                next.learners.retain(|l| l != s);
            }
        }
        let was = self.majority();
        let at = self.write(Entry {
            term: self.current_term,
            cmd: None,
            shops: Some(next),
        });
        if let Change::Join(s) = &c {
            self.next_index.insert(s.clone(), at);
            self.match_index.insert(s.clone(), 0);
        }
        self.changing = Some((at, from.to_string(), what.clone()));
        let mut out = vec![Raft::note(format!(
            "writes line {at}: shops {} ({what}; a majority is now {} of \
             {}, was {was})",
            self.shops,
            self.majority(),
            self.shops.voters.len()
        ))];
        out.extend(self.append_all(false));
        out.extend(self.advance_commit());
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

    /// Chapter 8, the PreVote gap: a pre-vote refused by a shop in a
    /// later term carries that term, and the pre-candidate takes it.
    #[test]
    fn a_refused_pre_vote_carries_the_refusers_term() {
        // tom: term 2, an empty ledger
        let mut tom = node("tom", Liveness::BOTH).with_ledger(&[], 2);
        let asked = Msg::PreVote {
            term: 2,
            last_log_index: 3,
            last_log_term: 1,
        };
        let from = "alan".to_string();
        let out = tom.handle(1_000, Input::Message { from, msg: asked });
        assert_eq!(
            notes(&out),
            ["refused alan's pre-vote: term 2 is not after its term 2"]
        );
        let reply = Msg::PreVoteReply {
            term: 2,
            granted: false,
        };
        assert_eq!(sends(&out), [("alan".to_string(), reply.clone())]);
        // alan: term 1, three lines; he takes tom's term from the refusal
        let mut alan = node("alan", Liveness::BOTH).with_ledger(&[1, 1, 1], 1);
        let from = "tom".to_string();
        let out = alan.handle(1_010, Input::Message { from, msg: reply });
        assert_eq!(alan.term(), 2);
        assert_eq!(notes(&out), ["term 1 -> 2: follower"]);
        // a refusal from an earlier term changes nothing
        let old = Msg::PreVoteReply {
            term: 1,
            granted: false,
        };
        let from = "ruth".to_string();
        assert!(
            alan.handle(1_020, Input::Message { from, msg: old })
                .is_empty()
        );
        assert_eq!(alan.term(), 2);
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
            round: 0,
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
            round: 0,
        };
        let out = ruth.handle(0, Input::Message { from, msg });
        assert_eq!(notes(&out), ["term 1 -> 4: steps down: follower"]);
        assert_eq!(ruth.role(), Role::Follower);
    }

    fn persists(out: &[Effect<Msg>]) -> Vec<String> {
        out.iter()
            .filter_map(|e| match e {
                Effect::Persist { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_vote_is_on_disk_before_the_reply_goes() {
        let mut alan = node("alan", Liveness::PLAIN);
        let out = alan.handle(0, ask(1, 0, 0));
        assert!(matches!(out[0], Effect::Persist { whole: false, .. }));
        assert_eq!(persists(&out), ["term 1\nvote none\nvote tom\n"]);
        let first_send =
            out.iter().position(|e| matches!(e, Effect::Send { .. }));
        assert!(first_send.is_some_and(|i| i > 0));
    }

    #[test]
    fn a_restart_keeps_the_vote_and_refuses_a_second() {
        let mut alan = node("alan", Liveness::PLAIN);
        let out = alan.handle(0, ask(1, 0, 0));
        let disk = persists(&out).concat();
        alan.restart(&disk).unwrap();
        let out = alan.handle(10, Input::Start);
        assert!(notes(&out)[0].starts_with(
            "restarts from 3 records on its disk: term 1, voted for tom"
        ));
        let from = "ruth".to_string();
        let msg = Msg::RequestVote {
            term: 1,
            last_log_index: 0,
            last_log_term: 0,
        };
        let out = alan.handle(20, Input::Message { from, msg });
        assert_eq!(
            notes(&out),
            ["refused ruth's vote: voted for tom in term 1"]
        );
        // with nothing on its disk, the same shop votes again
        alan.restart("").unwrap();
        let from = "ruth".to_string();
        let msg = Msg::RequestVote {
            term: 1,
            last_log_index: 0,
            last_log_term: 0,
        };
        let out = alan.handle(30, Input::Message { from, msg });
        assert_eq!(notes(&out)[1], "votes for ruth in term 1");
        assert!(alan.restart("vote\n").is_err());
    }

    #[test]
    fn a_snapshot_from_an_older_term_is_refused() {
        let mut alan = node("alan", Liveness::PLAIN).with_ledger(&[1], 3);
        let msg = Msg::InstallSnapshot {
            term: 2,
            last_included_index: 9,
            last_included_term: 2,
            store: BTreeMap::from([(1, 5)]),
            shops: Shops::of(&shops()),
        };
        let from = "ruth".to_string();
        let out = alan.handle(0, Input::Message { from, msg });
        assert_eq!(
            notes(&out),
            ["refused ruth's snapshot: term 2 is older than its term 3"]
        );
        assert_eq!((alan.snapshot_index(), alan.value(1)), (0, None));
    }

    #[test]
    fn a_snapshot_replaces_the_ledger_and_the_store() {
        let mut alan = node("alan", Liveness::PLAIN).with_ledger(&[1, 1], 1);
        let msg = Msg::InstallSnapshot {
            term: 2,
            last_included_index: 9,
            last_included_term: 2,
            store: BTreeMap::from([(1, 5)]),
            shops: Shops::of(&shops()),
        };
        let from = "ruth".to_string();
        let out = alan.handle(0, Input::Message { from, msg });
        assert!(matches!(out[0], Effect::Persist { whole: true, .. }));
        assert_eq!((alan.snapshot_index(), alan.last_index()), (9, 9));
        assert_eq!((alan.value(1), alan.commit_index()), (Some(5), 9));
        let disk = persists(&out).concat();
        assert!(disk.starts_with("snapshot 9 2 "));
    }

    /// ruth leading term `term`, with her blank line written (not yet
    /// committed).
    fn leading(term: Term) -> Raft {
        let mut ruth =
            node("ruth", Liveness::PLAIN).with_ledger(&[1], term - 1);
        ruth.handle(0, Input::Start);
        ruth.current_term = term;
        ruth.role = Role::Candidate;
        ruth.votes = BTreeSet::from(["ruth".into(), "alan".into()]);
        ruth.count_votes();
        ruth
    }

    fn change(ruth: &mut Raft, c: Change) -> Vec<String> {
        let from = "admin".to_string();
        notes(&ruth.handle(
            5,
            Input::Message {
                from,
                msg: Msg::Change(c),
            },
        ))
    }

    fn accept(ruth: &mut Raft, shop: &str, upto: Index) -> Vec<String> {
        let msg = Msg::AppendReply {
            term: ruth.term(),
            success: true,
            match_index: upto,
            round: 0,
        };
        let from = shop.to_string();
        notes(&ruth.handle(6, Input::Message { from, msg }))
    }

    #[test]
    fn no_change_before_a_line_of_the_leaders_term_is_committed() {
        let mut ruth = leading(2);
        assert_eq!(
            change(&mut ruth, Change::Join("jess".into())),
            [
                "refused \"jess joins as a learner\": no line of term 2 is committed yet"
            ]
        );
        accept(&mut ruth, "alan", 2);
        assert_eq!(ruth.commit_index(), 2);
        let out = change(&mut ruth, Change::Join("jess".into()));
        assert!(
            out[0].starts_with(
                "writes line 3: shops ruth tom alan; learner jess"
            )
        );
        assert!(ruth.shops().learns("jess"));
        // one change at a time
        assert_eq!(
            change(&mut ruth, Change::Leave("tom".into())),
            [
                "refused \"tom leaves\": the change at line 3 is not committed yet"
            ]
        );
        accept(&mut ruth, "alan", 3);
        // a learner is promoted only once it holds every committed line
        let out = change(&mut ruth, Change::Promote("jess".into()));
        assert_eq!(
            out,
            [
                "refused \"jess becomes a voter\": jess holds lines to 0, the \
              committed lines go to 3: not caught up"
            ]
        );
        accept(&mut ruth, "jess", 3);
        let out = change(&mut ruth, Change::Promote("jess".into()));
        assert!(out[0].contains("a majority is now 3 of 4, was 2"));
    }

    #[test]
    fn a_learner_never_stands() {
        let rng = Stream::new("test", "jess");
        let mut jess =
            Raft::new("jess", &shops(), Timing::PAPER, Liveness::PLAIN, rng);
        jess.handle(0, Input::Start);
        let id = jess.election_timer;
        let out = jess.handle(400, Input::Timer(id));
        assert_eq!(jess.role(), Role::Follower);
        assert!(sends(&out).is_empty());
        assert_eq!(jess.term(), 0);
    }
}
