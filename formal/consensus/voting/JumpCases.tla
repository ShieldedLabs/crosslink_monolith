----------------------------- MODULE JumpCases -----------------------------
EXTENDS Voting
VARIABLES weights, rounds, me, current

\* Three signers. A repeated position adds an earlier vote from the
\* same signer. Nil and vote kind have no effect on a jump.
Init ==
    /\ weights \in {<<1,1,1>>, <<1,2,3>>, <<5,2,1>>, <<1,1,2>>}
    /\ rounds \in [1..3 -> 0..3]
    /\ me \in 0..3
    /\ current \in 0..1
Next == UNCHANGED <<weights, rounds, me, current>>

Frame ==
    [i \in 1..4 |-> [signer |-> IF i = 4 THEN 1 ELSE i,
                     round |-> IF i = 4 THEN 0 ELSE rounds[i]]]

\* Independently count each seat once, using integer thresholds and
\* scanning every possible target, including rounds with no vote.
Total == weights[1] + weights[2] + weights[3]
Seat(i, r) == IF me # i /\ rounds[i] >= r THEN weights[i] ELSE 0
Mass(r) == Seat(1,r) + Seat(2,r) + Seat(3,r)
Reachable(r) == r > current /\ Mass(r) >= (Total \div 3) + 1

CorrectJump ==
    \A r \in 0..4 :
        WeightedPacketJump(weights, me, current, Frame, r) =
            ((r = current \/ Reachable(r)) /\ \A t \in (r+1)..4 : ~Reachable(t))

\* Rebuild the certificate from one position per seat. The correct target
\* always has a witness. Adding duplicate or local signatures must fail.
CorrectWitness ==
    \A r \in (current+1)..3 :
        LET proof == SelectSeq(SubSeq(Frame, 1, 3), LAMBDA v : v.signer # me /\ v.round >= r)
        IN /\ JumpCertificate(weights, me, Frame, r, proof) = Reachable(r)
           /\ ~JumpCertificate(weights, me, Frame, r, proof \o proof)
           /\ me > 0 => ~JumpCertificate(weights, me, Frame, r, Append(proof, Frame[me]))

StrictThresholds ==
    \A r \in 0..4 :
        LET seats == Support(Frame, me, r)
        IN /\ Quorum(weights, seats) = (Mass(r) >= ((2*Total) \div 3) + 1)
           /\ Witness(weights, seats) = (Mass(r) >= (Total \div 3) + 1)
=============================================================================
