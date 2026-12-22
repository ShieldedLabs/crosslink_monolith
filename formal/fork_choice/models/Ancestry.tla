---------------------------- MODULE Ancestry ----------------------------
EXTENDS Finality
CONSTANTS Strict, Fault
VARIABLES refs, tip

\* This is the tree of targets, TFCs for C1 or PoW blocks for C4.
\* A and B are siblings. X and Y extend their respective branches.
Parent == [G |-> "-", A |-> "G", B |-> "G", X |-> "A", Y |-> "B"]
RECURSIVE Path(_)
Path(b) == IF b = "-" THEN <<>> ELSE Append(Path(Parent[b]), b)
Height(b) == Len(Path(b))

\* Generate histories by checking only the previous edge. The invariant
\* examines the complete history against the path to the last target.
Allowed(b) ==
    CASE Fault = "Rank" -> Height(b) >= Height(tip)
         [] Fault = "Taller" -> Height(b) > Height(tip)
         [] OTHER ->
             /\ tip = "-" \/ Contains(Path(b), tip) \/ (Fault = "ClearPointer" /\ b = "-")
             /\ ~Strict \/ b # tip \/ Len(refs) = 1 \/ Fault = "Repeat"

Init ==
    /\ tip = IF Strict THEN "G" ELSE "-"
    /\ refs = <<tip>>

Next ==
    \/ UNCHANGED <<refs, tip>>
    \/ /\ Len(refs) < 5
       /\ tip' \in (IF Strict THEN DOMAIN Parent ELSE DOMAIN Parent \cup {"-"})
       /\ Allowed(tip')
       /\ refs' = Append(refs, tip')

C1 == CitationsOnOnePath(refs, Path(tip))
C4 == SnapshotsOnOnePath(refs, Path(tip))
==========================================================================
