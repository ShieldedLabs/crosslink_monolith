--------------------------- MODULE Handover ---------------------------
EXTENDS HandoverRule

\* Each height has one accepted decision identity. Offers may arrive in any
\* order. Application waits for the next height.
VARIABLES available, prefix
vars == <<available, prefix>>
Init == /\ available = {} /\ prefix = <<>>
Offer(h) == /\ h \notin available
            /\ available' = available \cup {h}
            /\ UNCHANGED prefix
Apply == \E h \in available :
            /\ Admissible(Len(prefix), h, Owner(h))
            /\ prefix' = Append(prefix, h)
            /\ UNCHANGED available
Next == (\E h \in Heights : Offer(h)) \/ Apply
Spec == /\ Init /\ [][Next]_vars
        /\ \A h \in Heights : WF_vars(Offer(h))
        /\ WF_vars(Apply)
OrderedPrefix == /\ Len(prefix) <= Target
                 /\ \A i \in 1..Len(prefix) : prefix[i] = i
EventuallyComplete == <>(Len(prefix) = Target)
======================================================================
