------------------------------- MODULE Rounds --------------------------------
EXTENDS Agreement
CONSTANT Flaw
VARIABLES weights, round, locks, polkas, certificates
vars == <<weights, round, locks, polkas, certificates>>

\* Seats 2–4 are correct. Allow the faulty first seat every vote.
\* Group by round irrespective of delivery. Nil can stand for a skipped vote
\* since the model imposes no obligation to participate. A node may sign even
\* if some other node has already decided. Each retained lock is local.
Good == 2..4
Values == {1, 2}
Fact(r, x) == [round |-> r, value |-> x]

Init ==
    /\ weights \in CASE Flaw = "Excess" -> {<<3, 2, 1, 1>>}
                      [] Flaw = "Overlap" -> {<<3, 1, 1, 1>>}
                      [] OTHER -> {<<1, 1, 1, 1>>, <<2, 2, 1, 1>>}
    /\ round = 0
    /\ locks = [n \in Good |-> Fact(0, 0)]
    /\ polkas = {} /\ certificates = {}

MayPrevote(n, x) ==
    \/ x = 0 \/ locks[n].value \in {0, x} \/ Flaw = "Forget"
    \/ \E p \in polkas : p.value = x /\ locks[n].round <= p.round /\ p.round < round

Certified(votes) ==
    LET support(x) == {1} \cup {n \in Good : votes[n] = x}
        enough(x) == IF Flaw = "Equality"
                     THEN 3 * Power(weights, support(x)) >= 2 * Power(weights, DOMAIN weights)
                     ELSE Quorum(weights, support(x))
    IN {x \in Values : enough(x)}

Cast ==
    \E pv \in [Good -> Values \cup {0}] :
        /\ \A n \in Good : MayPrevote(n, pv[n])
        /\ LET current == Certified(pv)
               allowed == IF Flaw = "Unbacked" THEN Values ELSE current
           IN \E pc \in [Good -> allowed \cup {0}] :
               /\ locks' = [n \in Good |-> IF pc[n] = 0 THEN locks[n] ELSE Fact(round, pc[n])]
               /\ polkas' = polkas \cup {Fact(round, x) : x \in current}
               /\ certificates' = certificates \cup {Fact(round, x) : x \in Certified(pc)}
               /\ round' = round + 1
               /\ UNCHANGED weights

Next == IF round = 3 THEN UNCHANGED vars ELSE Cast
Unique == UniquePolka(polkas)
Backed == DecisionHasPolka(polkas, certificates)
Consistent == SameDecision(certificates)
Barrier == LockBarrier(polkas, certificates)
=============================================================================
