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

\* P-072. At the three real allocation sites, assume an exclusive honest
\* proposer key and no rollback. A signed current proposal from this node
\* cannot return from the network before publication. A remote proposer
\* cannot hold this node's local reservation for the same round.
\* roles = <<current, valid, pending>>. A published intent has no lease.
LiveBodyCall(site, roles, intent, published) ==
    LET current == roles[1] # 0
        reserved == intent # 0 /\ ~published
    IN CASE site = "Candidate" -> ~current /\ intent = 0
         [] site = "Current" -> ~current /\ ~reserved
         [] site = "Decision" -> roles[3] = 0 /\ ~(current /\ reserved)
         [] OTHER -> FALSE

\* The caller must be in one of these states and find a free position.
\* The low-level allocator still has to reject a synthetic full pool.
LiveBodyAllocation(site, roles, intent, published, result) ==
    /\ LiveBodyCall(site, roles, intent, published)
    /\ result # 0
    /\ PoolBound("Body", roles, intent, published, result)

\* P-073. Zero denotes an absent field. A zero-length block has a real
\* digest. Even a position with no live reference must be well formed.
SlotState(b) ==
    IF b.header # 0 THEN "Complete"
    ELSE IF b.body # 0 THEN "Reserved" ELSE "Empty"

SlotIntegrity(image) ==
    /\ Len(image.bodies) = 3
    /\ \A i \in DOMAIN image.bodies :
        LET b == image.bodies[i]
        IN IF SlotState(b) = "Complete"
           THEN /\ b.signed /\ b.height = image.height /\ b.round # 0
                /\ b.value # 0 /\ b.value = b.body
           ELSE /\ ~b.signed /\ b.height = 0 /\ b.round = 0 /\ b.value = 0
    \* Signing can pause. The candidate owns the bytes exclusively until
    \* publication or retirement. A published intent no longer owns a slot.
    /\ LET p == image.intent
       IN (p.slot # 0 /\ ~p.published) =>
          /\ p.slot \in DOMAIN image.bodies
          /\ SlotState(image.bodies[p.slot]) = "Reserved"
          /\ p.value = image.bodies[p.slot].body

\* Two roles can share a complete proposal only by referring to the exact
\* same signed header. A re-proposal may have identical bytes at a new
\* round. Its certificate cannot be substituted for the earlier one.
ReferenceIntegrity(image) ==
    /\ SlotIntegrity(image)
    /\ \A i \in DOMAIN image.proposals :
        LET r == image.proposals[i]
        IN  /\ r.slot \in DOMAIN image.bodies
            /\ LET b == image.bodies[r.slot]
               IN  /\ SlotState(b) = "Complete"
                   /\ r.header = b.header
                   /\ r.kind = "Current" => b.round = image.round
                   /\ r.kind = "Polka" => b.round = image.validRound
                   /\ r.kind # "Current" =>
                      \E j \in DOMAIN image.certificates :
                          /\ image.certificates[j].kind = r.kind
                          /\ image.certificates[j].proposal = r.slot
    /\ \A i \in DOMAIN image.certificates :
        LET r == image.certificates[i]
        IN  /\ r.slot \in DOMAIN image.regions
            /\ LET c == image.regions[r.slot]
               IN  /\ r.digest = c.digest /\ c.digest = c.recomputed
                   /\ c.count = c.rows /\ c.verified /\ r.kind = c.kind
                   /\ IF r.kind = "Entry" THEN c.round = image.round
                      ELSE /\ \E j \in DOMAIN image.proposals :
                                  /\ image.proposals[j].kind = r.kind
                                  /\ image.proposals[j].slot = r.proposal
                           /\ c.value = image.bodies[r.proposal].body
                           /\ c.round = image.bodies[r.proposal].round
========================================================================
