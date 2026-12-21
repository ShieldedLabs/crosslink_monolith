------------------------- MODULE RetentionCases -------------------------
EXTENDS Retention
VARIABLE x
Init ==
    \/ x \in [pool : {"Body"}, roles : [1..3 -> 0..3], intent : 0..3, published : BOOLEAN]
    \/ x \in [pool : {"Certificate"}, roles : [1..3 -> 0..4], intent : {0}, published : {FALSE}]
    \/ x \in [pool : {"Image"}, staged : 1..3, pending : 1..3, proof : 1..4,
              published : BOOLEAN, sameBody : BOOLEAN]
Next == UNCHANGED x

\* Check every possible answer, including failure and the first out-of-range
\* index, against a separate scan of the three roles and the reservation.
AllocationCases ==
    x.pool # "Image" =>
        LET n == IF x.pool = "Body" THEN 3 ELSE 4
            canUse(i) == /\ i # x.roles[1] /\ i # x.roles[2] /\ i # x.roles[3]
                         /\ x.published \/ i # x.intent
        IN \A i \in 0..(n+1) :
            PoolBound(x.pool, x.roles, x.intent, x.published, i)
                = IF i = 0 THEN ~(\E j \in 1..n : canUse(j))
                           ELSE i <= n /\ canUse(i)

\* Header 11 names block 1. The proposer reused a slot for an unsigned body
\* and a decision for 1 arrived. While paused, its old header is still there.
\* Once published and subsequently released, the same slot can hold 1 again.
Image ==
    LET stagedValue == IF x.sameBody THEN 1 ELSE 2
        body(i) == IF i = x.staged /\ ~x.published THEN stagedValue ELSE 1
    IN [proposals |-> <<[slot |-> x.pending, header |-> 11]>>,
        bodies |-> [i \in 1..3 |-> [header |-> 11, value |-> 1, body |-> body(i)]],
        intent |-> [slot |-> x.staged, value |-> stagedValue, published |-> x.published],
        certificates |-> <<[slot |-> x.proof, digest |-> 7,
                            kind |-> "Decision", proposal |-> x.pending]>>,
        regions |-> [i \in 1..4 |-> [digest |-> 7, recomputed |-> 7, count |-> 3,
                                     rows |-> 3, kind |-> "Decision", value |-> 1]]]

\* A current proposal can have no certificate. Its header alone must
\* detect a body mismatch before a vote or decision exists.
Uncertified == [Image EXCEPT !.certificates = <<>>]

ReferenceCases ==
    x.pool = "Image" =>
        /\ ReferenceIntegrity(Image) = (x.published \/ x.staged # x.pending)
        /\ ReferenceIntegrity(Uncertified) = (x.published \/ x.staged # x.pending)
        /\ ~ReferenceIntegrity([Uncertified EXCEPT !.bodies[x.pending].body = 3])
        /\ ~ReferenceIntegrity([Image EXCEPT !.bodies[x.pending].header = 12])
        /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].recomputed = 8])
        /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].rows = 2])
        /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].value = 3])
        /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].kind = "Polka"])
        /\ ~ReferenceIntegrity([Image EXCEPT !.certificates[1].digest = 8])
        /\ ~x.published => ~ReferenceIntegrity([Image EXCEPT !.intent.value = 3])
==========================================================================
