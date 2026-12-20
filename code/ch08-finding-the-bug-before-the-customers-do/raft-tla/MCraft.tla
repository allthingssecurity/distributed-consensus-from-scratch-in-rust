------------------------------- MODULE MCraft -------------------------------
\* Chapter 8: bounds and one check for Diego Ongaro's raft.tla, the TLA+
\* spec of the whole of Raft from his PhD thesis (github.com/ongardie/
\* raft.tla, CC BY 4.0). raft.tla is not in this repository:
\* fetch-raft-tla.sh copies it, at a pinned commit, next to this file in
\* code/lab/out/ch08/raft-tla/, and TLC runs there.
EXTENDS raft

\* Keep each state small: terms up to 2, ledgers of one line, at most two
\* messages in flight, none of them twice.
MaxTerm == 2
MaxLog == 1
MaxMsgs == 2
StateConstraint ==
    /\ \A i \in Server : currentTerm[i] <= MaxTerm /\ Len(log[i]) <= MaxLog
    /\ \A m \in DOMAIN messages : messages[m] <= 1
    /\ Cardinality({m \in DOMAIN messages : messages[m] > 0}) <= MaxMsgs

\* Election safety, read from raft.tla's history of elections.
ElectionSafety ==
    \A e1, e2 \in elections : e1.eterm = e2.eterm => e1.eleader = e2.eleader
=============================================================================
