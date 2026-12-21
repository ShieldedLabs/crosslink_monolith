--------------------------- MODULE Retention ---------------------------
EXTENDS Naturals, Sequences

\* P-072. A fresh allocation may use any free position. Positions start at
\* one. Zero means an absent reference or a failed allocation.
\* Body roles are the current proposal, retained valid proposal and pending
\* decision. An unpublished proposal also reserves its body. Certificates
\* have three roles (round entry, valid proposal, pending decision) and
\* four positions, so a certificate allocation must always find space.
PoolBound(pool, roles, intent, published, result) ==
    LET slots == IF pool = "Body" THEN 1..3 ELSE 1..4
        held == {roles[i] : i \in DOMAIN roles} \ {0}
        reserved == IF published \/ intent = 0 THEN {} ELSE {intent}
        free == slots \ (held \cup reserved)
    IN  /\ held \cup reserved \subseteq slots
        /\ IF free = {} THEN pool = "Body" /\ result = 0
                        ELSE result \in free

\* P-073. Each live proposal names an exact signed header, and the stored
\* bytes must hash to the block ID in that header. An unpublished intent
\* holds only a body. Its slot may still contain an older header, so
\* no live proposal may use that slot until publication or release.
\* A certificate must match its reference, its stored votes and, for a
\* valid proposal or pending decision, the block it certifies.
ReferenceIntegrity(image) ==
    /\ \A i \in DOMAIN image.proposals :
        LET r == image.proposals[i]
            b == image.bodies[r.slot]
        IN  /\ r.slot \in DOMAIN image.bodies
            /\ r.header = b.header
            /\ b.value = b.body
    /\ LET p == image.intent
       IN (p.slot # 0 /\ ~p.published) =>
          /\ p.slot \in DOMAIN image.bodies
          /\ p.value = image.bodies[p.slot].body
          /\ \A i \in DOMAIN image.proposals : image.proposals[i].slot # p.slot
    /\ \A i \in DOMAIN image.certificates :
        LET r == image.certificates[i]
            c == image.regions[r.slot]
        IN  /\ r.slot \in DOMAIN image.regions
            /\ r.digest = c.digest /\ c.digest = c.recomputed
            /\ c.count = c.rows
            /\ r.kind = c.kind
            /\ r.kind # "Entry" =>
                (r.proposal \in DOMAIN image.bodies /\ c.value = image.bodies[r.proposal].body)
========================================================================
