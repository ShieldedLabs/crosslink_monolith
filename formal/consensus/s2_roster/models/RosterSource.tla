-------------------------- MODULE RosterSource --------------------------
EXTENDS Roster
CONSTANT Fault
VARIABLES snapshot, best, fin, previous, ready, selected
vars == <<snapshot, best, fin, previous, ready, selected>>

\* A and C have positive stake. B is empty. D contains an entry with no
\* voting power. E mixes positive and zero stake. ? has no aggregate.
M(key, power) == [key |-> key, power |-> power]
Stakes == [s \in {"A", "B", "C", "D", "E"} |->
           CASE s = "A" -> <<M("Alice", 10)>>
             [] s = "B" -> <<>>
             [] s = "C" -> <<M("Carol", 20)>>
             [] s = "D" -> <<M("Zero", 0)>>
             [] OTHER -> <<M("Alice", 10), M("Zero", 0)>>]
Prior == <<M("Pat", 5)>>
\* Fixture answers are independent of the predicate under test.
Expected(s, p) == CASE s \in {"A", "E"} -> Stakes["A"]
                    [] s = "C" -> Stakes["C"]
                    [] s = "?" -> <<>>
                    [] OTHER -> p

Init ==
    /\ snapshot \in {"A", "B", "C", "D", "E", "?"}
    /\ best \in {"A", "C"}
    /\ fin \in {"A", "C"}
    /\ previous \in {<<>>, Prior}
    /\ ready = IF Fault = "MissingFallback" /\ snapshot = "?"
               THEN TRUE ELSE Expected(snapshot, previous) # <<>>
    /\ selected = CASE Fault = "Best" -> Expected(best, previous)
                    [] Fault = "Fin" -> Expected(fin, previous)
                    [] Fault = "NoCarry" /\ snapshot = "B" -> <<>>
                    [] Fault = "Mixed" /\ snapshot = "E" -> Stakes["E"]
                    [] Fault = "ZeroOnly" /\ snapshot = "D" -> Stakes["D"]
                    [] Fault = "MissingFallback" /\ snapshot = "?" -> previous
                    [] OTHER -> Expected(snapshot, previous)

Next == UNCHANGED vars
Spec == Init /\ [][Next]_vars
S2Roster == RosterSource(snapshot, Stakes, previous, ready, selected)
===========================================================================
