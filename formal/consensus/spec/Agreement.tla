------------------------------ MODULE Agreement -----------------------------
EXTENDS Voting

\* # Agreement at one height
\*
\* A polka is a quorum of prevotes. A decision certificate is a quorum of
\* precommits. Each is represented by its round and non-nil value. Different
\* signer sets can establish the same fact. Compare rounds, not arrival times.
\* The roster is fixed. Faulty seats control at most one third of its weight.

UniquePolka(polkas) ==
    \A p, q \in polkas : p.round = q.round => p.value = q.value

DecisionHasPolka(polkas, certificates) ==
    certificates \subseteq polkas

LockBarrier(polkas, certificates) ==
    \A c \in certificates, p \in polkas : p.round >= c.round => p.value = c.value

SameDecision(certificates) ==
    \A a, b \in certificates : a.value = b.value

\* Include every signed vote of the correct engines. Give each faulty seat
\* a vote for every value, including conflicting ones. This can create more
\* possible certificates than the ones any engine actually received.
PossibleCertificates(weights, faulty, votes, phase) ==
    LET candidates == {v \in votes : v.phase = phase /\ v.value # 0}
        support(r, x) == faulty \cup Signers({v \in candidates : v.round = r /\ v.value = x})
        enough == {v \in candidates : Quorum(weights, support(v.round, v.value))}
    IN {[round |-> v.round, value |-> v.value] : v \in enough}

OutputsAgree(outputs, certificates) ==
    /\ outputs \subseteq certificates
    /\ SameDecision(outputs)
=============================================================================
