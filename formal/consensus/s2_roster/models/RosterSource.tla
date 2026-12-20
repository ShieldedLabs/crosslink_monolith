-------------------------- MODULE RosterSource --------------------------
EXTENDS Roster
CONSTANT Fault
VARIABLES snapshot, best, fin, previous, ready, selected
vars == <<snapshot, best, fin, previous, ready, selected>>

\* A and C have positive stake. B is empty. D contains an entry with no
\* voting power. ? is a missing block or aggregate, not an empty one.
M(key, power) == [key |-> key, power |-> power]
Stakes == [s \in {"A", "B", "C", "D"} |->
           CASE s = "A" -> <<M("Alice", 10)>>
             [] s = "B" -> <<>>
             [] s = "C" -> <<M("Carol", 20)>>
             [] OTHER -> <<M("Zero", 0)>>]
Prior == <<M("Pat", 5)>>
Expected(s, p) == IF s \in DOMAIN Stakes
               THEN IF HasStake(Stakes[s]) THEN Stakes[s]
                    ELSE IF HasStake(p) THEN p ELSE <<>>
               ELSE <<>>
Ready(s, p) == s \in DOMAIN Stakes /\ (HasStake(Stakes[s]) \/ HasStake(p))

Init ==
    /\ snapshot \in {"A", "B", "C", "D", "?"}
    /\ best \in {"A", "C"}
    /\ fin \in {"A", "C"}
    /\ previous \in {<<>>, Prior}
    /\ ready = IF Fault = "MissingFallback" /\ snapshot = "?"
               THEN TRUE ELSE Ready(snapshot, previous)
    /\ selected = CASE Fault = "Best" -> Expected(best, previous)
                    [] Fault = "Fin" -> Expected(fin, previous)
                    [] Fault = "NoCarry" /\ snapshot = "B" -> <<>>
                    [] Fault = "ZeroOnly" /\ snapshot = "D" -> Stakes["D"]
                    [] Fault = "MissingFallback" /\ snapshot = "?" -> previous
                    [] OTHER -> Expected(snapshot, previous)

Next == UNCHANGED vars
Spec == Init /\ [][Next]_vars
S2Roster == RosterSource(snapshot, Stakes, previous, ready, selected)
===========================================================================
