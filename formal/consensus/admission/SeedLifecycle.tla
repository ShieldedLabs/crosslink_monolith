-------------------------- MODULE SeedLifecycle --------------------------
EXTENDS Naturals

\* Desired policy experiment, independent of actual transport behavior.
\* One configured key remains desired. Pending and Connected are opaque STP
\* observations: neither proves authentication, delivery, or evidence service.
\* Local retry/capacity fairness and honest remote reachability are distinct
\* premises. Arbitrarily many finite failed attempts remain possible.
CONSTANTS RetryEnabled, HonestReachable
ASSUME /\ RetryEnabled \in BOOLEAN
       /\ HonestReachable \in BOOLEAN

VARIABLES desired, actual, disconnected
vars == <<desired, actual, disconnected>>
Init == /\ desired = TRUE
        /\ actual = "Absent"
        /\ disconnected = FALSE

\* Enabled only when the policy offers an attempt, including capacity.
Retry == /\ desired /\ RetryEnabled /\ actual = "Absent"
         /\ actual' = "Pending"
         /\ UNCHANGED <<desired, disconnected>>
Fail == /\ actual = "Pending"
        /\ actual' = "Absent"
        /\ UNCHANGED <<desired, disconnected>>
Connect == /\ actual = "Pending" /\ HonestReachable
           /\ actual' = "Connected"
           /\ UNCHANGED <<desired, disconnected>>
\* One observed session loss suffices to check reconnection without assuming
\* an eventual stable network or bounding connection lifetime.
Disconnect == /\ actual = "Connected" /\ ~disconnected
              /\ actual' = "Absent"
              /\ disconnected' = TRUE
              /\ UNCHANGED desired
Next == Retry \/ Fail \/ Connect \/ Disconnect \/ UNCHANGED vars
Spec == Init /\ [][Next]_vars
        /\ WF_vars(Retry)
        /\ SF_vars(Connect)

TypeOK == /\ desired \in BOOLEAN
          /\ actual \in {"Absent", "Pending", "Connected"}
          /\ disconnected \in BOOLEAN
DesiredRetained == desired
EventuallyConnected == <> (actual = "Connected")
Reconnected == (disconnected /\ actual # "Connected") ~> (actual = "Connected")
=============================================================================
