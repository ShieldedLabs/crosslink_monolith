----------------------------- MODULE Snapshots -----------------------------
EXTENDS BftFinalSnapshot, Sequences, Naturals
CONSTANT Fault
VARIABLES history, index, event, newest, chainSnapshot, publishedTFC, publishedSnapshot

\* A and B are siblings above the roster block G. The best PoW chain
\* contains A. The first decision after genesis can repeat G.
FirstHeader == [Genesis |-> "A", Repeat |-> "B", Left |-> "A2", Right |-> "B2"]
Parent == [A |-> "G", B |-> "G", A2 |-> "A", B2 |-> "B"]
Snapshot == [Genesis |-> "G", Repeat |-> "G", Left |-> "A", Right |-> "B"]

Init ==
    /\ history \in {<<"Genesis", "Repeat", "Left">>, <<"Genesis", "Right">>}
    /\ index = 1
    /\ event = "Applied"
    /\ newest = "Genesis"
    /\ chainSnapshot = "G"
    /\ publishedTFC = "Genesis"
    /\ publishedSnapshot = "G"

\* Replay the same decisions after restart. In a dropped chain the last
\* snapshot block is gone, but its hash remains in the stored TFC.
Publish(kind, i) ==
    LET tfc == history[i]
        block == Snapshot[tfc]
    IN /\ UNCHANGED history
       /\ event' = kind
       /\ index' = i
       /\ newest' = tfc
       /\ chainSnapshot' =
            CASE Fault = "OldSnapshot" /\ kind = "Dropped" /\ block = "B" -> chainSnapshot
              [] Fault = "BestSibling" /\ block = "B" -> "A"
              [] Fault = "Header" -> FirstHeader[tfc]
              [] OTHER -> block
       /\ publishedTFC' = IF Fault = "StaleTip" THEN publishedTFC ELSE tfc
       /\ publishedSnapshot' = IF Fault = "StaleWatch" THEN publishedSnapshot ELSE chainSnapshot'

Next ==
    IF index < Len(history) THEN Publish(event, index + 1)
    ELSE IF event = "Applied" THEN
        \/ Publish("Restored", 1)
        \/ newest = "Right" /\ Publish("Dropped", 1)
    ELSE UNCHANGED <<history, index, event, newest, chainSnapshot, publishedTFC, publishedSnapshot>>

B1 ==
    SnapshotMatches(newest, Parent[FirstHeader[newest]], chainSnapshot,
                    publishedTFC, publishedSnapshot)
============================================================================
