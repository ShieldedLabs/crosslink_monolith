----------------------------- MODULE Activation -----------------------------
EXTENDS InitialFinality, Sequences

\* Two possible histories with different roster blocks. The selected chain
\* can change at h1, then again at h2, where h1 is beyond the reorg limit.
\* No block cites a TFC, so no L1 advance can end the initial period.
CONSTANT Fault
VARIABLES chain, previous, fin

H1 == 1
H2 == 3
RosterBlocks == {"A", "X"}
Height(path) == Len(path) - 1

Init ==
    /\ chain = <<"G">>
    /\ previous = "-"
    /\ fin = "-"

\* This policy models the node independently of the pass condition below.
ChooseMarker(path) ==
    LET height == Height(path)
        initial == path[H1 + 1]
        normal == IF fin # "-" \/ height < H2 THEN fin ELSE initial
    IN CASE Fault = "WaitForTFC" -> "-"
         [] Fault = "Early" /\ height = H2 - 1 -> initial
         [] Fault = "Reset" /\ height = H2 /\ Height(chain) = H2 -> "-"
         [] Fault = "WrongBranch" /\ height = H2 -> IF initial = "A" THEN "X" ELSE "A"
         [] OTHER -> normal

Select(path) ==
    /\ chain' = path
    /\ previous' = fin
    /\ fin' = ChooseMarker(path)

Next ==
    CASE Height(chain) = 0 -> \E b \in RosterBlocks : Select(Append(chain, b))
      [] Height(chain) = 1 ->
           \/ Select(Append(chain, IF chain[2] = "A" THEN "B" ELSE "Y"))
           \/ chain[2] = "A" /\ Select(<<"G", "X">>)
      [] Height(chain) = 2 -> Select(Append(chain, IF chain[2] = "A" THEN "C" ELSE "Z"))
      [] Height(chain) = 3 ->
           \/ chain[4] = "C" /\ Select([chain EXCEPT ![4] = "D"])
           \/ Select(Append(chain, CASE chain[4] = "C" -> "E"
                                    [] chain[4] = "D" -> "F"
                                    [] OTHER -> "W"))
      [] OTHER -> UNCHANGED <<chain, previous, fin>>

L3 ==
    LET atH1 == IF Height(chain) < H1 THEN "-" ELSE chain[H1 + 1]
    IN InitialFinality(Height(chain), H2, atH1, previous, fin)
=============================================================================
