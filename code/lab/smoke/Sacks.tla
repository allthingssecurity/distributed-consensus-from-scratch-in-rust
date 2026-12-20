---------------------------- MODULE Sacks ----------------------------
\* The lab's smoke test for TLC (code/lab/run-template.sh), not a chapter's
\* spec: a shop with three sacks of flour sells one at a time and never
\* has fewer than none. TLC checks every state the spec allows.
EXTENDS Naturals

VARIABLE sacks

Init == sacks = 3
Sell == sacks > 0 /\ sacks' = sacks - 1
Next == Sell \/ UNCHANGED sacks

NeverNegative == sacks >= 0
=======================================================================
