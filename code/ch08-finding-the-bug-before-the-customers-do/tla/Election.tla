------------------------------ MODULE Election ------------------------------
\* Chapter 8: Raft's election, and nothing else, as rules for TLC to check.
\* No ledgers, no clocks, no network code: three shops, their terms and
\* votes, and the messages between them. A message sits in the set `msgs`
\* once sent, so it may be taken late, taken twice, or never taken: the
\* simulator's lost, copied and slow messages, all at once.
\* Adapted from the book's research probe (research/probe/tla/), which was
\* written for the book; the rules are those of quorate's src/raft/node.rs
\* (`stand`, `request_vote`, `count_votes`) without PreVote and CheckQuorum.
EXTENDS Naturals, FiniteSets

CONSTANTS Shop,       \* the shops: {ruth, tom, alan}
          MaxTerm,    \* no shop stands past this term (keeps the states finite)
          Nil,        \* "no vote yet"
          VoteTwice   \* TRUE: the planted bug, a shop votes again in a term

VARIABLES currentTerm, state, votedFor, votesGranted, msgs, leaders

vars == <<currentTerm, state, votedFor, votesGranted, msgs, leaders>>

\* More than half the shops.
Quorum(S) == Cardinality(S) * 2 > Cardinality(Shop)

Init == /\ currentTerm = [s \in Shop |-> 0]
        /\ state = [s \in Shop |-> "Follower"]
        /\ votedFor = [s \in Shop |-> Nil]
        /\ votesGranted = [s \in Shop |-> {}]
        /\ msgs = {}
        /\ leaders = {}      \* every <<term, shop>> that ever won, for the check

\* A follower or candidate hears no leader and stands in the next term
\* (quorate: `stand`).
Timeout(s) ==
    /\ state[s] \in {"Follower", "Candidate"}
    /\ currentTerm[s] < MaxTerm
    /\ currentTerm' = [currentTerm EXCEPT ![s] = @ + 1]
    /\ state' = [state EXCEPT ![s] = "Candidate"]
    /\ votedFor' = [votedFor EXCEPT ![s] = s]
    /\ votesGranted' = [votesGranted EXCEPT ![s] = {s}]
    /\ msgs' = msgs \cup {[type |-> "RequestVote", term |-> currentTerm[s] + 1,
                           from |-> s, to |-> t] : t \in Shop \ {s}}
    /\ UNCHANGED leaders

\* A message from a later term makes its receiver a follower in that term,
\* with no vote given yet (quorate: `see_term`).
StepDown(s, t) ==
    /\ t > currentTerm[s]
    /\ currentTerm' = [currentTerm EXCEPT ![s] = t]
    /\ state' = [state EXCEPT ![s] = "Follower"]
    /\ votedFor' = [votedFor EXCEPT ![s] = Nil]
    /\ votesGranted' = [votesGranted EXCEPT ![s] = {}]
    /\ UNCHANGED <<msgs, leaders>>

\* One vote a term (quorate: `request_vote`). With VoteTwice the shop says
\* yes to every candidate of its term, as the hunt's planted bug does.
HandleRequestVote(m) ==
    /\ m.type = "RequestVote"
    /\ m.term = currentTerm[m.to]
    /\ LET s == m.to
           grant == IF VoteTwice THEN TRUE
                    ELSE votedFor[s] \in {Nil, m.from}
       IN /\ votedFor' = IF grant /\ ~VoteTwice
                           THEN [votedFor EXCEPT ![s] = m.from] ELSE votedFor
          /\ msgs' = msgs \cup {[type |-> "Vote", term |-> m.term, from |-> s,
                                 to |-> m.from, granted |-> grant]}
    /\ UNCHANGED <<currentTerm, state, votesGranted, leaders>>

\* A candidate counts a yes from its own term.
HandleVote(m) ==
    /\ m.type = "Vote"
    /\ m.term = currentTerm[m.to]
    /\ state[m.to] = "Candidate"
    /\ m.granted
    /\ votesGranted' = [votesGranted EXCEPT ![m.to] = @ \cup {m.from}]
    /\ UNCHANGED <<currentTerm, state, votedFor, msgs, leaders>>

\* A majority's votes make a leader (quorate: `count_votes`).
BecomeLeader(s) ==
    /\ state[s] = "Candidate"
    /\ Quorum(votesGranted[s])
    /\ state' = [state EXCEPT ![s] = "Leader"]
    /\ leaders' = leaders \cup {<<currentTerm[s], s>>}
    /\ UNCHANGED <<currentTerm, votedFor, votesGranted, msgs>>

Next == \/ \E s \in Shop : Timeout(s) \/ BecomeLeader(s)
        \/ \E m \in msgs : \/ StepDown(m.to, m.term)
                           \/ HandleRequestVote(m)
                           \/ HandleVote(m)

Spec == Init /\ [][Next]_vars

\* Election safety (Ongaro and Ousterhout, 2014, Figure 3): at most one
\* leader in a term.
ElectionSafety == \A a, b \in leaders : a[1] = b[1] => a[2] = b[2]

TypeOK == /\ currentTerm \in [Shop -> 0..MaxTerm]
          /\ state \in [Shop -> {"Follower", "Candidate", "Leader"}]
=============================================================================
