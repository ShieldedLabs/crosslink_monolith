------------------------- MODULE HistoryModel -------------------------
EXTENDS PointerHistory, TLC

\* Two valid certificates for TFC 1 have different signer sets.
A == [height |-> 1, signers |-> "A"]
B == [height |-> 1, signers |-> "B"]
G == [height |-> 0, signers |-> "unsigned"]
C == [height |-> 2, signers |-> "C"]
VARIABLES powA, powB, bft, phase
vars == <<powA, powB, bft, phase>>
Init ==
    /\ powA = <<>>
    /\ powB = <<>>
    /\ bft = <<>>
    /\ phase = 0
StepA ==
    /\ phase = 0
    /\ PoWStep(powA, A, powA')
    /\ PoWStep(powB, B, powB')
    /\ BFTStep(bft, G, bft')
    /\ phase' = 1
RepeatAndDecide ==
    /\ phase = 1
    /\ PoWStep(powB, B, powB')
    /\ BFTStep(bft, A, bft')
    /\ UNCHANGED powA
    /\ phase' = 2
SkipAndFork ==
    /\ phase = 2
    /\ PoWStep(powB, C, powB')
    /\ PoWStep(powA, C, powA')
    /\ UNCHANGED bft
    /\ phase' = 3
Next == StepA \/ RepeatAndDecide \/ SkipAndFork

Independent ==
    /\ (phase = 1 => powA = <<A>> /\ bft[1] = G)
    /\ (phase = 2 => powB = <<B>> /\ bft = <<G, A>>)
    /\ (phase = 3 => powA = <<A, C>> /\ powB = <<B, C>>)
    /\ (phase = 1 => powA # powB)
    /\ ~PoWStep(<<A>>, B, <<A, B>>)
    /\ ~PoWStep(<<A>>, Null, <<A>>)
    /\ PoWStep(<<G>>, C, <<G, C>>)
    /\ ~BFTStep(<<G>>, C, <<G, C>>)
Spec == Init /\ [][Next]_vars
=============================================================================
