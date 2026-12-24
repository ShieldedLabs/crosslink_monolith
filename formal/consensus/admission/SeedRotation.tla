--------------------------- MODULE SeedRotation ---------------------------
EXTENDS Naturals

\* Conditional per-key selection after a capacity decision can be offered.
\* Two synthetic configured keys, each either pending, connected or eligible.
\* One selection starts at most one fresh attempt and skips keys already held.
\* No packet or handshake is modeled. Failure consumes a selection opportunity.
CONSTANTS BInitiallyConnected, AllowFailure, ResetOthersOnFailure
ASSUME /\ BInitiallyConnected \in BOOLEAN
       /\ AllowFailure \in BOOLEAN
       /\ ResetOthersOnFailure \in BOOLEAN
       /\ ResetOthersOnFailure => AllowFailure

Keys == {"A", "B"}
None == "None"
Bound == 3
VARIABLES pending, connected, cursor, started, opportunities
vars == <<pending, connected, cursor, started, opportunities>>

Init ==
    /\ pending = {}
    /\ connected = IF BInitiallyConnected THEN {"B"} ELSE {}
    /\ cursor \in Keys
    /\ started = {}
    /\ opportunities = 0

Other(k) == IF k = "A" THEN "B" ELSE "A"
Eligible == Keys \ (pending \cup connected)
Selected == IF cursor \in Eligible THEN cursor ELSE Other(cursor)

Start ==
    /\ opportunities < Bound
    /\ Eligible # {}
    /\ pending' = pending \cup {Selected}
    /\ cursor' = Other(Selected)
    /\ started' = started \cup {Selected}
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED connected

\* A failed attempt is removed only for its own key unless the negative
\* session-isolation control explicitly discards other connected sessions.
Fail ==
    /\ opportunities < Bound
    /\ AllowFailure
    /\ \E k \in pending :
          /\ pending' = pending \ {k}
          /\ connected' = IF ResetOthersOnFailure THEN {} ELSE connected
          /\ opportunities' = opportunities + 1
          /\ UNCHANGED <<cursor, started>>

Skip ==
    /\ opportunities < Bound
    /\ Eligible = {}
    /\ opportunities' = opportunities + 1
    /\ UNCHANGED <<pending, connected, cursor, started>>

Done == opportunities = Bound /\ UNCHANGED vars
Next == Start \/ Fail \/ Skip \/ Done
Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ pending \subseteq Keys
    /\ connected \subseteq Keys
    /\ pending \cap connected = {}
    /\ cursor \in Keys
    /\ started \subseteq Keys
    /\ opportunities \in 0..Bound

BothStartedByTwo ==
    BInitiallyConnected \/ (opportunities = 2 => started = Keys)
OtherSessionRetained ==
    ~BInitiallyConnected \/ "B" \in connected
=============================================================================
