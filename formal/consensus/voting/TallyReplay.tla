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

ObservedRows ==
    LET a == Rows[row]
    IN VoteTable(a.weights, a.before, a.own, a.frame, a.new, a.after)

ObservedPower ==
    LET a == Rows[row]
    IN \A phase \in {"V", "C"} :
          LET ids == Signers({v \in Ballots(a.after) : v.phase = phase})
          IN /\ a.counts[phase].power = Power(a.weights, ids)
             /\ a.counts[phase].quorum = Quorum(a.weights, ids)
=============================================================================
