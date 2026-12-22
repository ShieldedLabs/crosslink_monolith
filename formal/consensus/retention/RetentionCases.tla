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

\* Quantify over every role assignment at each call site. An alias can
\* only reduce the occupied set. The full pool without the caller guards
\* is independently exercised as a negative control in the Rust replay.
SpaceAtCalls ==
    x.pool = "Body" =>
        \A site \in {"Candidate", "Current", "Decision"} :
            LiveBodyCall(site, x.roles, x.intent, x.published) =>
                /\ \E i \in 1..3 : LiveBodyAllocation(site, x.roles, x.intent, x.published, i)
                /\ ~PoolBound("Body", x.roles, x.intent, x.published, 0)

\* 0 means absent, so 1 and 2 stand for two consecutive rounds here.
Empty == [header |-> 0, body |-> 0, value |-> 0, signed |-> FALSE, height |-> 0, round |-> 0]
Reserved(v) == [Empty EXCEPT !.body = v]
Complete(v, r) == [header |-> 10+r, body |-> v, value |-> v,
                    signed |-> TRUE, height |-> 1, round |-> r]

\* Reuse an old slot for a new candidate. An older decision can still
\* arrive while signing is paused. After publication the old intent does
\* not prevent reuse of a subsequently released slot.
Image ==
    LET v == IF x.sameBody THEN 1 ELSE 2
        body(i) == CASE i = x.staged /\ ~x.published -> Reserved(v)
                     [] i = x.pending /\ (i # x.staged \/ x.published) -> Complete(1,1)
                     [] i = x.staged /\ x.published /\ i # x.pending -> Complete(v,2)
                     [] OTHER -> Empty
        proof == [digest |-> 7, recomputed |-> 7, count |-> 3, rows |-> 3, verified |-> TRUE,
                  kind |-> "Decision", value |-> 1, round |-> 1]
    IN [height |-> 1, round |-> 2, validRound |-> 0,
        proposals |-> <<[slot |-> x.pending, header |-> 11, kind |-> "Decision"]>>,
        bodies |-> [i \in 1..3 |-> body(i)],
        intent |-> [slot |-> x.staged, value |-> v, published |-> x.published],
        certificates |-> <<[slot |-> x.proof, digest |-> 7,
                            kind |-> "Decision", proposal |-> x.pending]>>,
        regions |-> [i \in 1..4 |-> proof]]

\* Isolate constraints that could otherwise mask one another. Include
\* a current proposal sharing a slot with the exact decision header.
Current == [slot |-> x.pending, header |-> 11, kind |-> "Current"]
Single == [Image EXCEPT !.round = 1, !.proposals = <<Current>>, !.certificates = <<>>]
Shared == [Image EXCEPT !.round = 1, !.proposals = Append(@, Current)]
Valid == [Image EXCEPT !.validRound = 1, !.proposals[1].kind = "Polka",
          !.certificates[1].kind = "Polka", !.regions[x.proof].kind = "Polka"]
Entry == [Image EXCEPT !.proposals = <<>>, !.regions[x.proof].round = 2,
          !.certificates = <<[slot |-> x.proof, digest |-> 7, kind |-> "Entry", proposal |-> 0]>>,
          !.regions[x.proof].kind = "Entry", !.regions[x.proof].value = 0]
Spare == CHOOSE i \in 1..3 : i # x.pending /\ i # x.staged
WithSpare(b) == [Image EXCEPT !.bodies[Spare] = b]

ReferenceCases ==
    x.pool = "Image" =>
        LET ok == x.published \/ x.staged # x.pending
        IN  /\ ReferenceIntegrity(Image) = ok
            /\ ReferenceIntegrity(Single) = ok
            /\ ReferenceIntegrity(Shared) = ok
            /\ ReferenceIntegrity(Valid) = ok
            /\ ReferenceIntegrity(Entry)
            /\ ~ReferenceIntegrity([Entry EXCEPT !.regions[x.proof].round = 1])
            /\ ~ReferenceIntegrity([Single EXCEPT !.bodies[x.pending].body = 3])
            /\ ~ReferenceIntegrity([Single EXCEPT !.round = 2])
            /\ ~ReferenceIntegrity([Valid EXCEPT !.validRound = 2])
            /\ ~ReferenceIntegrity([Shared EXCEPT !.proposals[2].header = 12])
            /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].round = 2])
            /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].recomputed = 8])
            /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].rows = 2])
            /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].value = 3])
            /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].kind = "Polka"])
            /\ ~ReferenceIntegrity([Image EXCEPT !.regions[x.proof].verified = FALSE])
            /\ ~ReferenceIntegrity([Image EXCEPT !.certificates[1].digest = 8])
            /\ ~ReferenceIntegrity([Image EXCEPT !.certificates = <<>>])
            /\ ~ReferenceIntegrity([Image EXCEPT !.proposals = <<>>])
            /\ ReferenceIntegrity(WithSpare(Reserved(1))) = ok
            /\ ReferenceIntegrity(WithSpare(Complete(1,1))) = ok
            /\ ~ReferenceIntegrity(WithSpare([Complete(1,1) EXCEPT !.body = 2]))
            /\ ~ReferenceIntegrity(WithSpare([Complete(1,1) EXCEPT !.signed = FALSE]))
            /\ ~ReferenceIntegrity(WithSpare([Complete(1,1) EXCEPT !.height = 2]))
            /\ ~ReferenceIntegrity(WithSpare([Complete(1,1) EXCEPT !.round = 0]))
            /\ ~ReferenceIntegrity(WithSpare(Complete(0,1)))
            /\ ~ReferenceIntegrity(WithSpare([Empty EXCEPT !.signed = TRUE]))
            /\ ~ReferenceIntegrity(WithSpare([Empty EXCEPT !.value = 1]))
            /\ ~ReferenceIntegrity(WithSpare([Empty EXCEPT !.round = 1]))
            /\ ~ReferenceIntegrity(WithSpare([Empty EXCEPT !.height = 1]))
            /\ ~x.published =>
               /\ ~ReferenceIntegrity([Image EXCEPT !.intent.value = 3])
               /\ ~ReferenceIntegrity([Image EXCEPT !.bodies[x.staged] = Empty])
               /\ ~ReferenceIntegrity([Image EXCEPT !.bodies[x.staged] = Complete(1,1)])
==========================================================================
