--------------------------- MODULE TallyReplay ---------------------------
EXTENDS Voting
CONSTANT Rows
VARIABLE row
Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

ObservedJump ==
    LET a == Rows[row]
    IN /\ IF a.started THEN WeightedPacketJump(a.weights, a.me, a.old, a.frame, a.new)
          ELSE a.new = a.old
       /\ IF a.old = a.new THEN a.target = 0 /\ a.proof = <<>>
          ELSE /\ a.new = a.target
               /\ JumpCertificate(a.weights, a.me, a.frame, a.new, a.proof)

\* P-071 covers the active tables on both sides of the transition.
\* Incoming frames may carry several votes for the same slot.
ObservedBound ==
    LET a == Rows[row]
    IN /\ VoteTableBound(a.weights, a.before)
       /\ VoteTableBound(a.weights, a.own)
       /\ VoteTableBound(a.weights, a.after)

ObservedRows ==
    LET a == Rows[row]
    IN VoteTable(a.weights, a.before, a.own, a.frame, a.new, a.after)

\* Check the reported sum in the original units even when only the threshold
\* comparisons fit TLC after reducing the weights. Add four 16-bit columns.
RECURSIVE RawSum(_, _, _, _, _)
RawSum(raw, ids, reported, i, carry) ==
    IF i = 5 THEN carry = 0
    ELSE LET sum == carry + Power([j \in DOMAIN raw |-> raw[j][i]], ids)
         IN /\ reported[i] = sum % 65536
            /\ RawSum(raw, ids, reported, i+1, sum \div 65536)

ObservedPower ==
    LET a == Rows[row]
    IN \A phase \in {"V", "C"} :
          LET ids == Signers({v \in Ballots(a.after) : v.phase = phase})
          IN /\ RawSum(a.raw, ids, a.counts[phase].power, 1, 0)
             /\ a.counts[phase].quorum = Quorum(a.weights, ids)
=============================================================================
