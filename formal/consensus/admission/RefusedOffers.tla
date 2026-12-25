------------------------- MODULE RefusedOffers -------------------------
EXTENDS Naturals, FiniteSets, Sequences

CONSTANTS Rule, Repeat
ASSUME /\ Rule \in {"Rotate", "FixedClass", "Forget", "Pin"}
       /\ Repeat \in BOOLEAN
\* Separate projection of recurring refusals in the opt-in consumer inbox.
\* One free whole record per service interval. All four stable authenticated
\* identities fit. 0 and 1 share a class. 2 and 3 share the other. Peer 1 repeats
\* every interval unless the upstream control suppresses a granted turn.
\* This model neither schedules STP events nor credits downstream completion.
Clients == 0..3
ClassOf(p) == IF p >= 2 THEN 1 ELSE 0
Members(q) == {q[i] : i \in DOMAIN q}
Orders == {q \in [1..4 -> Clients] : Members(q) = Clients}
None == 4
VARIABLES claim, queue, preferred, age, hidden
ingress == <<claim, queue, preferred, age, hidden>>
InitialInbox == /\ claim = None /\ queue = <<>> /\ preferred \in 0..1
                /\ age = 0 /\ hidden = FALSE

NextClaim(q) ==
    LET first == SelectSeq(q, LAMBDA p : ClassOf(p) = preferred)
    IN IF q = <<>> \/ Rule = "Forget" THEN None
       ELSE IF first = <<>> THEN Head(q) ELSE Head(first)

Interval(offers) ==
    LET visible == Members(offers)
        winner == IF claim = None THEN Head(offers)
                  ELSE IF claim \in visible THEN claim ELSE None
        old == SelectSeq(queue, LAMBDA p : p # winner)
        joined == old \o SelectSeq(offers, LAMBDA p : p # winner /\ p \notin Members(old))
        next == IF Rule = "Pin" /\ winner = None THEN claim ELSE NextClaim(joined)
    IN /\ Repeat \/ ~hidden \/ 1 \in visible
       /\ Repeat => 1 \in visible
       /\ hidden' = (1 \notin visible)
       /\ claim' = next
       /\ preferred' = IF Rule = "FixedClass" THEN 1 ELSE 1 - preferred
       /\ queue' = SelectSeq(joined, LAMBDA p : p # next)
       /\ age' = IF winner = 1 THEN 0 ELSE IF age < 5 THEN age + 1 ELSE 5

InboxStep == \E order \in Orders, visible \in SUBSET Clients :
                /\ visible # {}
                /\ Interval(SelectSeq(order, LAMBDA p : p \in visible))
InboxSpec == InitialInbox /\ [][InboxStep]_ingress
DistinctWaiters == /\ Members(queue) \subseteq Clients
                   /\ Len(queue) = Cardinality(Members(queue))
                   /\ claim \notin Members(queue)
WithinFive == age < 5
EarlierInbox == age < 4
=============================================================================
