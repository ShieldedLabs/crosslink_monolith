---------------------------- MODULE counterexample ----------------------------

EXTENDS detail_refinement_optimized

(* Constant initialization state *)
ConstInit == TRUE

(* Initial state [_transition(0)] *)
State0 ==
  beforeKernel
      = [lockId |-> SetAsFun({ <<0, 1>>, <<1, 1>> }),
        lockRound |-> SetAsFun({ <<0, 0>>, <<1, 0>> }),
        pc |->
          { <<0, 0, 1>>,
            <<1, 0, 1>>,
            <<2, 0, 0>>,
            <<2, 0, 1>>,
            <<2, 0, 2>>,
            <<2, 1, 0>>,
            <<2, 1, 1>>,
            <<2, 1, 2>>,
            <<3, 0, 0>>,
            <<3, 0, 1>>,
            <<3, 0, 2>>,
            <<3, 1, 0>>,
            <<3, 1, 1>>,
            <<3, 1, 2>> },
        pv |->
          { <<0, 0, 1>>,
            <<0, 1, 2>>,
            <<1, 0, 1>>,
            <<1, 1, 2>>,
            <<2, 0, 0>>,
            <<2, 0, 1>>,
            <<2, 0, 2>>,
            <<2, 1, 0>>,
            <<2, 1, 1>>,
            <<2, 1, 2>>,
            <<3, 0, 0>>,
            <<3, 0, 1>>,
            <<3, 0, 2>>,
            <<3, 1, 0>>,
            <<3, 1, 1>>,
            <<3, 1, 2>> },
        round |-> SetAsFun({ <<0, 1>>, <<1, 1>> })]
    /\ detailRefinement_d_headers
      = { [round |-> 0, salt |-> 0, value |-> 1, vr |-> -1],
        [round |-> 0, salt |-> 1, value |-> 1, vr |-> -1] }
    /\ detailRefinement_d_nodes
      = SetAsFun({ <<
          0, [decision |-> 0,
            entry |->
              { [kind |-> 0, round |-> 1, signer |-> 0, value |-> 0],
                [kind |-> 1, round |-> 0, signer |-> 1, value |-> 2],
                [kind |-> 1, round |-> 0, signer |-> 3, value |-> 2],
                [kind |-> 1, round |-> 1, signer |-> 1, value |-> 1],
                [kind |-> 1, round |-> 1, signer |-> 3, value |-> 0],
                [kind |-> 2, round |-> 0, signer |-> 3, value |-> 1],
                [kind |-> 2, round |-> 1, signer |-> 1, value |-> 0],
                [kind |-> 2, round |-> 1, signer |-> 2, value |-> 2] },
            hasPending |-> FALSE,
            hasSlot |-> FALSE,
            justified |-> FALSE,
            lockRound |-> 0,
            lockValue |-> 1,
            ownPC |-> -1,
            ownPV |-> 2,
            pc |->
              SetAsFun({ <<0, (-1)>>, <<1, (-1)>>, <<2, (-1)>>, <<3, (-1)>> }),
            pending |-> [round |-> 0, salt |-> 1, value |-> 1, vr |-> -1],
            pendingStatus |-> 1,
            phase |-> 1,
            pv |->
              SetAsFun({ <<0, (-1)>>, <<1, (-1)>>, <<2, (-1)>>, <<3, (-1)>> }),
            round |-> 1,
            slot |-> [round |-> 0, salt |-> 1, value |-> 1, vr |-> -1],
            status |-> 2,
            validRound |-> 0,
            validValue |-> 1]
        >>,
        <<
          1, [decision |-> 0,
            entry |-> {[kind |-> 2, round |-> 0, signer |-> 1, value |-> 2]},
            hasPending |-> FALSE,
            hasSlot |-> FALSE,
            justified |-> FALSE,
            lockRound |-> 0,
            lockValue |-> 1,
            ownPC |-> -1,
            ownPV |-> 2,
            pc |->
              SetAsFun({ <<0, (-1)>>, <<1, (-1)>>, <<2, (-1)>>, <<3, (-1)>> }),
            pending |-> [round |-> 1, salt |-> 1, value |-> 2, vr |-> 0],
            pendingStatus |-> 1,
            phase |-> 1,
            pv |->
              SetAsFun({ <<0, (-1)>>, <<1, (-1)>>, <<2, (-1)>>, <<3, (-1)>> }),
            round |-> 1,
            slot |-> [round |-> 1, salt |-> 0, value |-> 2, vr |-> 0],
            status |-> 1,
            validRound |-> 0,
            validValue |-> 1]
        >> })
    /\ detailRefinement_d_signed
      = { [kind |-> 0, round |-> 0, signer |-> 2, value |-> 0],
        [kind |-> 0, round |-> 0, signer |-> 3, value |-> 0],
        [kind |-> 0, round |-> 1, signer |-> 2, value |-> 0],
        [kind |-> 0, round |-> 1, signer |-> 3, value |-> 0],
        [kind |-> 1, round |-> 0, signer |-> 0, value |-> 1],
        [kind |-> 1, round |-> 0, signer |-> 1, value |-> 1],
        [kind |-> 1, round |-> 0, signer |-> 2, value |-> 0],
        [kind |-> 1, round |-> 0, signer |-> 2, value |-> 1],
        [kind |-> 1, round |-> 0, signer |-> 2, value |-> 2],
        [kind |-> 1, round |-> 0, signer |-> 3, value |-> 0],
        [kind |-> 1, round |-> 0, signer |-> 3, value |-> 1],
        [kind |-> 1, round |-> 0, signer |-> 3, value |-> 2],
        [kind |-> 1, round |-> 1, signer |-> 0, value |-> 2],
        [kind |-> 1, round |-> 1, signer |-> 1, value |-> 2],
        [kind |-> 1, round |-> 1, signer |-> 2, value |-> 0],
        [kind |-> 1, round |-> 1, signer |-> 2, value |-> 1],
        [kind |-> 1, round |-> 1, signer |-> 2, value |-> 2],
        [kind |-> 1, round |-> 1, signer |-> 3, value |-> 0],
        [kind |-> 1, round |-> 1, signer |-> 3, value |-> 1],
        [kind |-> 1, round |-> 1, signer |-> 3, value |-> 2],
        [kind |-> 2, round |-> 0, signer |-> 0, value |-> 1],
        [kind |-> 2, round |-> 0, signer |-> 1, value |-> 1],
        [kind |-> 2, round |-> 0, signer |-> 2, value |-> 0],
        [kind |-> 2, round |-> 0, signer |-> 2, value |-> 1],
        [kind |-> 2, round |-> 0, signer |-> 2, value |-> 2],
        [kind |-> 2, round |-> 0, signer |-> 3, value |-> 0],
        [kind |-> 2, round |-> 0, signer |-> 3, value |-> 1],
        [kind |-> 2, round |-> 0, signer |-> 3, value |-> 2],
        [kind |-> 2, round |-> 1, signer |-> 2, value |-> 0],
        [kind |-> 2, round |-> 1, signer |-> 2, value |-> 1],
        [kind |-> 2, round |-> 1, signer |-> 2, value |-> 2],
        [kind |-> 2, round |-> 1, signer |-> 3, value |-> 0],
        [kind |-> 2, round |-> 1, signer |-> 3, value |-> 1],
        [kind |-> 2, round |-> 1, signer |-> 3, value |-> 2] }
    /\ didStep = FALSE

(* State1 [_transition(0)] *)
State1 ==
  beforeKernel
      = [lockId |-> SetAsFun({ <<0, 1>>, <<1, 1>> }),
        lockRound |-> SetAsFun({ <<0, 0>>, <<1, 0>> }),
        pc |->
          { <<0, 0, 1>>,
            <<1, 0, 1>>,
            <<2, 0, 0>>,
            <<2, 0, 1>>,
            <<2, 0, 2>>,
            <<2, 1, 0>>,
            <<2, 1, 1>>,
            <<2, 1, 2>>,
            <<3, 0, 0>>,
            <<3, 0, 1>>,
            <<3, 0, 2>>,
            <<3, 1, 0>>,
            <<3, 1, 1>>,
            <<3, 1, 2>> },
        pv |->
          { <<0, 0, 1>>,
            <<0, 1, 2>>,
            <<1, 0, 1>>,
            <<1, 1, 2>>,
            <<2, 0, 0>>,
            <<2, 0, 1>>,
            <<2, 0, 2>>,
            <<2, 1, 0>>,
            <<2, 1, 1>>,
            <<2, 1, 2>>,
            <<3, 0, 0>>,
            <<3, 0, 1>>,
            <<3, 0, 2>>,
            <<3, 1, 0>>,
            <<3, 1, 1>>,
            <<3, 1, 2>> },
        round |-> SetAsFun({ <<0, 1>>, <<1, 1>> })]
    /\ detailRefinement_d_headers
      = { [round |-> 0, salt |-> 0, value |-> 1, vr |-> -1],
        [round |-> 0, salt |-> 1, value |-> 1, vr |-> -1] }
    /\ detailRefinement_d_nodes
      = SetAsFun({ <<
          0, [decision |-> 0,
            entry |->
              { [kind |-> 0, round |-> 1, signer |-> 0, value |-> 0],
                [kind |-> 1, round |-> 0, signer |-> 1, value |-> 2],
                [kind |-> 1, round |-> 0, signer |-> 3, value |-> 2],
                [kind |-> 1, round |-> 1, signer |-> 1, value |-> 1],
                [kind |-> 1, round |-> 1, signer |-> 3, value |-> 0],
                [kind |-> 2, round |-> 0, signer |-> 3, value |-> 1],
                [kind |-> 2, round |-> 1, signer |-> 1, value |-> 0],
                [kind |-> 2, round |-> 1, signer |-> 2, value |-> 2] },
            hasPending |-> FALSE,
            hasSlot |-> FALSE,
            justified |-> FALSE,
            lockRound |-> 0,
            lockValue |-> 1,
            ownPC |-> -1,
            ownPV |-> 2,
            pc |->
              SetAsFun({ <<0, (-1)>>, <<1, (-1)>>, <<2, (-1)>>, <<3, (-1)>> }),
            pending |-> [round |-> 0, salt |-> 1, value |-> 1, vr |-> -1],
            pendingStatus |-> 1,
            phase |-> 1,
            pv |->
              SetAsFun({ <<0, (-1)>>, <<1, (-1)>>, <<2, (-1)>>, <<3, (-1)>> }),
            round |-> 1,
            slot |-> [round |-> 0, salt |-> 1, value |-> 1, vr |-> -1],
            status |-> 2,
            validRound |-> 0,
            validValue |-> 1]
        >>,
        <<
          1, [decision |-> 0,
            entry |-> {[kind |-> 2, round |-> 0, signer |-> 1, value |-> 2]},
            hasPending |-> FALSE,
            hasSlot |-> FALSE,
            justified |-> FALSE,
            lockRound |-> 0,
            lockValue |-> 1,
            ownPC |-> 0,
            ownPV |-> 2,
            pc |-> SetAsFun({ <<0, (-1)>>, <<1, 0>>, <<2, (-1)>>, <<3, (-1)>> }),
            pending |-> [round |-> 1, salt |-> 1, value |-> 2, vr |-> 0],
            pendingStatus |-> 1,
            phase |-> 2,
            pv |->
              SetAsFun({ <<0, (-1)>>, <<1, (-1)>>, <<2, (-1)>>, <<3, (-1)>> }),
            round |-> 1,
            slot |-> [round |-> 1, salt |-> 0, value |-> 2, vr |-> 0],
            status |-> 1,
            validRound |-> 0,
            validValue |-> 1]
        >> })
    /\ detailRefinement_d_signed
      = { [kind |-> 0, round |-> 0, signer |-> 2, value |-> 0],
        [kind |-> 0, round |-> 0, signer |-> 3, value |-> 0],
        [kind |-> 0, round |-> 1, signer |-> 2, value |-> 0],
        [kind |-> 0, round |-> 1, signer |-> 3, value |-> 0],
        [kind |-> 1, round |-> 0, signer |-> 0, value |-> 1],
        [kind |-> 1, round |-> 0, signer |-> 1, value |-> 1],
        [kind |-> 1, round |-> 0, signer |-> 2, value |-> 0],
        [kind |-> 1, round |-> 0, signer |-> 2, value |-> 1],
        [kind |-> 1, round |-> 0, signer |-> 2, value |-> 2],
        [kind |-> 1, round |-> 0, signer |-> 3, value |-> 0],
        [kind |-> 1, round |-> 0, signer |-> 3, value |-> 1],
        [kind |-> 1, round |-> 0, signer |-> 3, value |-> 2],
        [kind |-> 1, round |-> 1, signer |-> 0, value |-> 2],
        [kind |-> 1, round |-> 1, signer |-> 1, value |-> 2],
        [kind |-> 1, round |-> 1, signer |-> 2, value |-> 0],
        [kind |-> 1, round |-> 1, signer |-> 2, value |-> 1],
        [kind |-> 1, round |-> 1, signer |-> 2, value |-> 2],
        [kind |-> 1, round |-> 1, signer |-> 3, value |-> 0],
        [kind |-> 1, round |-> 1, signer |-> 3, value |-> 1],
        [kind |-> 1, round |-> 1, signer |-> 3, value |-> 2],
        [kind |-> 2, round |-> 0, signer |-> 0, value |-> 1],
        [kind |-> 2, round |-> 0, signer |-> 1, value |-> 1],
        [kind |-> 2, round |-> 0, signer |-> 2, value |-> 0],
        [kind |-> 2, round |-> 0, signer |-> 2, value |-> 1],
        [kind |-> 2, round |-> 0, signer |-> 2, value |-> 2],
        [kind |-> 2, round |-> 0, signer |-> 3, value |-> 0],
        [kind |-> 2, round |-> 0, signer |-> 3, value |-> 1],
        [kind |-> 2, round |-> 0, signer |-> 3, value |-> 2],
        [kind |-> 2, round |-> 1, signer |-> 1, value |-> 0],
        [kind |-> 2, round |-> 1, signer |-> 2, value |-> 0],
        [kind |-> 2, round |-> 1, signer |-> 2, value |-> 1],
        [kind |-> 2, round |-> 1, signer |-> 2, value |-> 2],
        [kind |-> 2, round |-> 1, signer |-> 3, value |-> 0],
        [kind |-> 2, round |-> 1, signer |-> 3, value |-> 1],
        [kind |-> 2, round |-> 1, signer |-> 3, value |-> 2] }
    /\ didStep = TRUE

(* The following formula holds true in the last state and violates the invariant *)
InvariantViolation == ~(didStep = FALSE)

================================================================================
(* Created by Apalache on Sun Nov 29 20:04:01 CET 2026 *)
(* https://github.com/apalache-mc/apalache *)
