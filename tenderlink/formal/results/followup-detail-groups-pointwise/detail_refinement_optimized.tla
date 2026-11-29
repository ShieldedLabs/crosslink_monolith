---------------------- MODULE detail_refinement_optimized ----------------------

EXTENDS Integers, Sequences, FiniteSets, TLC, Apalache, Variants

VARIABLE
  (*
    @type: Bool;
  *)
  didStep

VARIABLE
  (*
    @type: { lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) };
  *)
  beforeKernel

(*
  @type: (() => Set(Int));
*)
correct == { 0, 1 }

VARIABLE
  (*
    @type: (Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_nodes

VARIABLE
  (*
    @type: Set({ kind: Int, round: Int, signer: Int, value: Int });
  *)
  detailRefinement_d_signed

(*
  @type: (() => (Int -> Int));
*)
detailRefinement_d_WEIGHTS ==
  SetAsFun({ <<0, 3>>, <<1, 3>>, <<2, 1>>, <<3, 1>> })

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_FAULTY == { 2, 3 }

(*
  @type: (() => Int);
*)
detailRefinement_d_MAX_ROUND == 1

(*
  @type: (() => Int);
*)
detailRefinement_d_prevote == 1

(*
  @type: (() => Int);
*)
detailRefinement_d_precommit == 2

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_VALUES == { 1, 2 }

(*
  @type: (() => Int);
*)
detailRefinement_d_nil == 0

(*
  @type: (() => Int);
*)
detailRefinement_d_absent == -1

(*
  @type: ((Int, Int, Int) => { round: Int, salt: Int, value: Int, vr: Int });
*)
detailRefinement_d_header(detailRefinement_d_r_2203, detailRefinement_d_v_2203, detailRefinement_d_vr_2203) ==
  [round |-> detailRefinement_d_r_2203,
    value |-> detailRefinement_d_v_2203,
    vr |-> detailRefinement_d_vr_2203,
    salt |-> 0]

(*
  @type: (() => Int);
*)
detailRefinement_d_propose == 0

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_VALID == { 1, 2 }

VARIABLE
  (*
    @type: Set({ round: Int, salt: Int, value: Int, vr: Int });
  *)
  detailRefinement_d_headers

(*
  @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int, Int, Int) => Set(Int));
*)
detailRefinement_d_tupleSigners(detailRefinement_d_vs_2322, detailRefinement_d_r_2322,
detailRefinement_d_k_2322, detailRefinement_d_v_2322) ==
  {
    (detailRefinement_d_x_2320["signer"]):
      detailRefinement_d_x_2320 \in
        {
          detailRefinement_d_x_2314 \in detailRefinement_d_vs_2322:
            (detailRefinement_d_x_2314["round"] = detailRefinement_d_r_2322
                /\ detailRefinement_d_x_2314["kind"] = detailRefinement_d_k_2322)
              /\ detailRefinement_d_x_2314["value"] = detailRefinement_d_v_2322
        }
  }

(*
  @type: ((Int, Int, Int, Int) => { kind: Int, round: Int, signer: Int, value: Int });
*)
detailRefinement_d_vote(detailRefinement_d_p_2185, detailRefinement_d_r_2185, detailRefinement_d_k_2185,
detailRefinement_d_v_2185) ==
  [signer |-> detailRefinement_d_p_2185,
    round |-> detailRefinement_d_r_2185,
    kind |-> detailRefinement_d_k_2185,
    value |-> detailRefinement_d_v_2185]

(*
  @type: (() => Int);
*)
detailRefinement_d_decided == 3

(*
  @type: ((Seq({ kind: Int, round: Int, signer: Int, value: Int })) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_toSet(detailRefinement_d_xs_2113) ==
  (LET (*
    @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), { kind: Int, round: Int, signer: Int, value: Int }) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA1(detailRefinement_d_ss_2111, detailRefinement_d_v_2111) ==
    detailRefinement_d_ss_2111 \union {detailRefinement_d_v_2111}
  IN
  ApaFoldSeqLeft(__QUINT_LAMBDA1, {}, detailRefinement_d_xs_2113))

(*
  @type: (({ kind: Int, round: Int, signer: Int, value: Int }, { kind: Int, round: Int, signer: Int, value: Int }) => Bool);
*)
detailRefinement_d_better(detailRefinement_d_a_2648, detailRefinement_d_b_2648) ==
  detailRefinement_d_a_2648["round"] > detailRefinement_d_b_2648["round"]
    \/ (detailRefinement_d_a_2648["round"] = detailRefinement_d_b_2648["round"]
      /\ (detailRefinement_d_a_2648["kind"] > detailRefinement_d_b_2648["kind"]
        \/ (detailRefinement_d_a_2648["kind"]
            = detailRefinement_d_b_2648["kind"]
          /\ detailRefinement_d_a_2648["value"]
            < detailRefinement_d_b_2648["value"])))

(*
  @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int })) => Seq({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_toList(detailRefinement_d_ss_2129) ==
  (LET (*
    @type: ((Seq({ kind: Int, round: Int, signer: Int, value: Int }), { kind: Int, round: Int, signer: Int, value: Int }) => Seq({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA4(detailRefinement_d_xs_2127, detailRefinement_d_v_2127) ==
    Append(detailRefinement_d_xs_2127, detailRefinement_d_v_2127)
  IN
  ApaFoldSet(__QUINT_LAMBDA4, <<>>, detailRefinement_d_ss_2129))

(*
  @type: (() => Set(Int));
*)
members == { 0, 1, 2, 3 }

(*
  @type: (() => Set(Int));
*)
rounds == { 0, 1 }

(*
  @type: (() => Set(Int));
*)
roundOrAbsent == { (-1), 0, 1 }

(*
  @type: (() => Set(Int));
*)
values == { 0, 1, 2 }

(*
  @type: (() => Set(Int));
*)
rowValues == { (-1), 0, 1, 2 }

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int })) => { lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) });
*)
project(ns_1196, ss_1196) ==
    [pv |-> {t \in (members \X rounds \X values):
                detailRefinement_d_vote(t[1], t[2], 1, t[3]) \in ss_1196},
      pc |-> {t \in (members \X rounds \X values):
                detailRefinement_d_vote(t[1], t[2], 2, t[3]) \in ss_1196},
    round |-> [ p_1172 \in correct |-> ns_1196[p_1172]["round"] ],
    lockRound |-> [ p_1182 \in correct |-> ns_1196[p_1182]["lockRound"] ],
    lockId |-> [ p_1192 \in correct |-> ns_1196[p_1192]["lockValue"] ]]

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int })) => { lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) });
*)
DRReferenceProject(ns_1196, ss_1196) ==
  [pv |->
      {
        (<<v_1139["signer"], v_1139["round"], v_1139["value"]>>):
          v_1139 \in { v_1126 \in ss_1196: v_1126["kind"] = 1 }
      },
    pc |->
      {
        (<<v_1162["signer"], v_1162["round"], v_1162["value"]>>):
          v_1162 \in { v_1149 \in ss_1196: v_1149["kind"] = 2 }
      },
    round |-> [ p_1172 \in correct |-> ns_1196[p_1172]["round"] ],
    lockRound |-> [ p_1182 \in correct |-> ns_1196[p_1182]["lockRound"] ],
    lockId |-> [ p_1192 \in correct |-> ns_1196[p_1192]["lockValue"] ]]

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_members == DOMAIN detailRefinement_d_WEIGHTS

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_rounds == 0 .. detailRefinement_d_MAX_ROUND

(*
  @type: ((Set(Int)) => Int);
*)
detailRefinement_d_weight(detailRefinement_d_ss_1995) ==
  (LET (*
    @type: ((Int, Int) => Int);
  *)
  __QUINT_LAMBDA0(detailRefinement_d_w_1993, detailRefinement_d_p_1993) ==
    detailRefinement_d_w_1993
      + (detailRefinement_d_WEIGHTS)[detailRefinement_d_p_1993]
  IN
  ApaFoldSet(__QUINT_LAMBDA0, 0, detailRefinement_d_ss_1995))

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }) => Bool);
*)
detailRefinement_d_permits(detailRefinement_d_n_3469) ==
  (detailRefinement_d_n_3469["lockRound"] = detailRefinement_d_absent
      \/ detailRefinement_d_n_3469["lockValue"]
        = detailRefinement_d_n_3469["slot"]["value"])
    \/ ((detailRefinement_d_n_3469["slot"]["vr"] >= 0
        /\ detailRefinement_d_n_3469["justified"])
      /\ detailRefinement_d_n_3469["lockRound"]
        <= detailRefinement_d_n_3469["slot"]["vr"])

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_nilPC(detailRefinement_d_p_3774) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3774]
  IN
  (detailRefinement_d_n)["phase"] = detailRefinement_d_prevote
    /\ (detailRefinement_d_n)["ownPC"] = detailRefinement_d_absent
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3774] =
            [
              [
                [
                  (detailRefinement_d_n) EXCEPT
                    !["phase"] = detailRefinement_d_precommit
                ] EXCEPT
                  !["ownPC"] = detailRefinement_d_nil
              ] EXCEPT
                !["pc"] =
                  [
                    (detailRefinement_d_n)["pc"] EXCEPT
                      ![detailRefinement_d_p_3774] = detailRefinement_d_nil
                  ]
            ]
      ]
    /\ detailRefinement_d_signed'
      := detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3774, (detailRefinement_d_n)[
          "round"
        ], (detailRefinement_d_precommit), (detailRefinement_d_nil)))}
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: (() => { round: Int, salt: Int, value: Int, vr: Int });
*)
detailRefinement_d_noHeader ==
  detailRefinement_d_header(0, (detailRefinement_d_nil), (detailRefinement_d_absent))

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_decide(detailRefinement_d_p_4156) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_4156]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ (detailRefinement_d_n)["hasPending"]
    /\ (detailRefinement_d_n)["pendingStatus"] = 1
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_4156] =
            [
              [
                (detailRefinement_d_n) EXCEPT
                  !["phase"] = detailRefinement_d_decided
              ] EXCEPT
                !["decision"] = (detailRefinement_d_n)["pending"]["value"]
            ]
      ]
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int, Int) => Bool);
*)
detailRefinement_d_verdictOK(detailRefinement_d_v_2282, detailRefinement_d_status_2282) ==
  (detailRefinement_d_status_2282 = 0
      \/ (detailRefinement_d_status_2282 = 1
        /\ detailRefinement_d_v_2282 \in detailRefinement_d_VALID))
    \/ (detailRefinement_d_status_2282 = 2
      /\ ~(detailRefinement_d_v_2282 \in detailRefinement_d_VALID))

(*
  @type: ((Int, { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_selected(detailRefinement_d_p_2699, detailRefinement_d_n_2699,
detailRefinement_d_packet_2699) ==
  LET (*
    @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  detailRefinement_d_future ==
    {
      detailRefinement_d_v_2675 \in
        detailRefinement_d_toSet(detailRefinement_d_packet_2699):
        detailRefinement_d_v_2675["signer"] /= detailRefinement_d_p_2699
          /\ detailRefinement_d_v_2675["round"]
            > detailRefinement_d_n_2699["round"]
    }
  IN
  {
    detailRefinement_d_v_2696 \in detailRefinement_d_future:
      ~(\E detailRefinement_d_w_2693 \in detailRefinement_d_future:
        detailRefinement_d_w_2693["signer"]
            = detailRefinement_d_v_2696["signer"]
          /\ detailRefinement_d_better(detailRefinement_d_w_2693, detailRefinement_d_v_2696))
  }

(*
  @type: (() => Bool);
*)
detailRefinement_d_stutter ==
  detailRefinement_d_nodes' := detailRefinement_d_nodes
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int, Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_byzantineVotes(detailRefinement_d_p_2455, detailRefinement_d_r_2455) ==
  (LET (*
    @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA5(detailRefinement_d_vs_2453, detailRefinement_d_v_2453) ==
    detailRefinement_d_vs_2453
      \union { (detailRefinement_d_vote(detailRefinement_d_p_2455, detailRefinement_d_r_2455,
        (detailRefinement_d_prevote), detailRefinement_d_v_2453)),
        (detailRefinement_d_vote(detailRefinement_d_p_2455, detailRefinement_d_r_2455,
        (detailRefinement_d_precommit), detailRefinement_d_v_2453)) }
  IN
  ApaFoldSet(__QUINT_LAMBDA5, {(detailRefinement_d_vote(detailRefinement_d_p_2455,
  detailRefinement_d_r_2455, 0, (detailRefinement_d_nil)))}, (detailRefinement_d_VALUES
    \union {(detailRefinement_d_nil)})))

(*
  @type: ((Int, Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
*)
detailRefinement_d_byzantineHeaders(detailRefinement_d_r_2488, detailRefinement_d_v_2488) ==
  (LET (*
    @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
  *)
  __QUINT_LAMBDA8(detailRefinement_d_hs_2486, detailRefinement_d_vr_2486) ==
    detailRefinement_d_hs_2486
      \union { (detailRefinement_d_header(detailRefinement_d_r_2488, detailRefinement_d_v_2488,
        detailRefinement_d_vr_2486)),
        [
          (detailRefinement_d_header(detailRefinement_d_r_2488, detailRefinement_d_v_2488,
          detailRefinement_d_vr_2486)) EXCEPT
            !["salt"] = 1
        ] }
  IN
  ApaFoldSet(__QUINT_LAMBDA8, {}, { __detail_vr \in { -1, 0 }: __detail_vr < detailRefinement_d_r_2488 }))

(*
  @type: ((Set(<<Int, Int, Int>>), Int, Int) => Bool);
*)
kernelVoted(vs_1241, p_1241, r_1241) ==
  \E v_1239 \in values: <<p_1241, r_1241, v_1239>> \in vs_1241

(*
  @type: (() => Bool);
*)
capture ==
  beforeKernel' := project(detailRefinement_d_nodes, detailRefinement_d_signed)

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_correct ==
  detailRefinement_d_members \ detailRefinement_d_FAULTY

(*
  @type: ((Int) => Int);
*)
detailRefinement_d_leader(detailRefinement_d_r_2033) ==
  detailRefinement_d_r_2033 % 4

(*
  @type: (() => Int);
*)
detailRefinement_d_total ==
  detailRefinement_d_weight((detailRefinement_d_members))

(*
  @type: ((Int, Bool) => Bool);
*)
detailRefinement_d_castPV(detailRefinement_d_p_3579, detailRefinement_d_timeout_3579) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3579]
  IN
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_ready ==
    (detailRefinement_d_n)["hasSlot"]
      /\ ((detailRefinement_d_n)["status"] = 2
        \/ ((detailRefinement_d_n)["status"] = 1
          /\ ((detailRefinement_d_n)["slot"]["vr"] = detailRefinement_d_absent
            \/ (detailRefinement_d_n)["justified"])))
  IN
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_v ==
    IF (~detailRefinement_d_timeout_3579 /\ (detailRefinement_d_n)["status"] = 1)
      /\ detailRefinement_d_permits((detailRefinement_d_n))
    THEN (detailRefinement_d_n)["slot"]["value"]
    ELSE detailRefinement_d_nil
  IN
  (detailRefinement_d_n)["phase"] = detailRefinement_d_propose
    /\ (detailRefinement_d_n)["ownPV"] = detailRefinement_d_absent
    /\ (detailRefinement_d_timeout_3579 \/ detailRefinement_d_ready)
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3579] =
            [
              [
                [
                  (detailRefinement_d_n) EXCEPT
                    !["phase"] = detailRefinement_d_prevote
                ] EXCEPT
                  !["ownPV"] = detailRefinement_d_v
              ] EXCEPT
                !["pv"] =
                  [
                    (detailRefinement_d_n)["pv"] EXCEPT
                      ![detailRefinement_d_p_3579] = detailRefinement_d_v
                  ]
            ]
      ]
    /\ detailRefinement_d_signed'
      := detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3579, (detailRefinement_d_n)[
          "round"
        ], (detailRefinement_d_prevote), (detailRefinement_d_v)))}
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: (((Int -> Int), Int) => Set(Int));
*)
detailRefinement_d_rowSigners(detailRefinement_d_row_2356, detailRefinement_d_v_2356) ==
  {
    detailRefinement_d_p_2354 \in detailRefinement_d_members:
      detailRefinement_d_row_2356[detailRefinement_d_p_2354]
        = detailRefinement_d_v_2356
  }

(*
  @type: (((Int -> Int)) => Set(Int));
*)
detailRefinement_d_rowOccupied(detailRefinement_d_row_2386) ==
  {
    detailRefinement_d_p_2384 \in detailRefinement_d_members:
      detailRefinement_d_row_2386[detailRefinement_d_p_2384]
        /= detailRefinement_d_absent
  }

(*
  @type: (() => (Int -> Int));
*)
detailRefinement_d_emptyRow ==
  [
    detailRefinement_d___2213 \in detailRefinement_d_members |->
      detailRefinement_d_absent
  ]

(*
  @type: ((Int, Int) => Bool);
*)
detailRefinement_d_validate(detailRefinement_d_p_4041, detailRefinement_d_status_4041) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_4041]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ (detailRefinement_d_n)["hasSlot"]
    /\ (detailRefinement_d_n)["status"] = 0
    /\ detailRefinement_d_verdictOK((detailRefinement_d_n)["slot"]["value"], detailRefinement_d_status_4041)
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_4041] =
            [
              [
                (detailRefinement_d_n) EXCEPT
                  !["status"] = detailRefinement_d_status_4041
              ] EXCEPT
                !["pendingStatus"] =
                  IF (detailRefinement_d_status_4041 = 1
                      /\ (detailRefinement_d_n)["hasPending"])
                    /\ (detailRefinement_d_n)["pending"]["value"]
                      = (detailRefinement_d_n)["slot"]["value"]
                  THEN 1
                  ELSE (detailRefinement_d_n)["pendingStatus"]
            ]
      ]
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int, Int) => Bool);
*)
detailRefinement_d_validatePending(detailRefinement_d_p_4112, detailRefinement_d_status_4112) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_4112]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ (detailRefinement_d_n)["hasPending"]
    /\ (detailRefinement_d_n)["pendingStatus"] = 0
    /\ detailRefinement_d_verdictOK((detailRefinement_d_n)["pending"]["value"], detailRefinement_d_status_4112)
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_4112] =
            [
              [
                (detailRefinement_d_n) EXCEPT
                  !["pendingStatus"] = detailRefinement_d_status_4112
              ] EXCEPT
                !["status"] =
                  IF (detailRefinement_d_status_4112 = 1
                      /\ (detailRefinement_d_n)["hasSlot"])
                    /\ (detailRefinement_d_n)["slot"]["value"]
                      = (detailRefinement_d_n)["pending"]["value"]
                  THEN 1
                  ELSE (detailRefinement_d_n)["status"]
            ]
      ]
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
voteUniverse ==
  (LET (*
    @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA7(vs_100, p_100) ==
    (LET (*
      @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
    *)
    __QUINT_LAMBDA6(rs_98, r_98) ==
      rs_98 \union detailRefinement_d_byzantineVotes(p_100, r_98)
    IN
    ApaFoldSet(__QUINT_LAMBDA6, vs_100, (rounds)))
  IN
  ApaFoldSet(__QUINT_LAMBDA7, {}, (members)))

(*
  @type: (() => Set({ round: Int, salt: Int, value: Int, vr: Int }));
*)
headerUniverse ==
  (LET (*
    @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
  *)
  __QUINT_LAMBDA10(hs_120, r_120) ==
    (LET (*
      @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
    *)
    __QUINT_LAMBDA9(vs_118, v_118) ==
      vs_118 \union detailRefinement_d_byzantineHeaders(r_120, v_118)
    IN
    ApaFoldSet(__QUINT_LAMBDA9, hs_120, { 1, 2 }))
  IN
  ApaFoldSet(__QUINT_LAMBDA10, {}, (rounds)))

(*
  @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_allFaultyVotes ==
  (LET (*
    @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA12(detailRefinement_d_vs_2505, detailRefinement_d_p_2505) ==
    (LET (*
      @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
    *)
    __QUINT_LAMBDA11(detailRefinement_d_rs_2503, detailRefinement_d_r_2503) ==
      detailRefinement_d_rs_2503
        \union detailRefinement_d_byzantineVotes(detailRefinement_d_p_2505, detailRefinement_d_r_2503)
    IN
    ApaFoldSet(__QUINT_LAMBDA11, detailRefinement_d_vs_2505, (detailRefinement_d_rounds)))
  IN
  ApaFoldSet(__QUINT_LAMBDA12, {}, (detailRefinement_d_FAULTY)))

(*
  @type: ((Set(Int)) => Bool);
*)
detailRefinement_d_quorum(detailRefinement_d_ss_2012) ==
  3 * detailRefinement_d_weight(detailRefinement_d_ss_2012)
    > 2 * detailRefinement_d_total

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Int, Set({ kind: Int, round: Int, signer: Int, value: Int })) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_enter(detailRefinement_d_n_2602, detailRefinement_d_r_2602, detailRefinement_d_entry_2602) ==
  [
    [
      [
        [
          [
            [
              [
                [
                  [
                    [
                      [
                        detailRefinement_d_n_2602 EXCEPT
                          !["round"] = detailRefinement_d_r_2602
                      ] EXCEPT
                        !["phase"] = detailRefinement_d_propose
                    ] EXCEPT
                      !["hasSlot"] = FALSE
                  ] EXCEPT
                    !["justified"] = FALSE
                ] EXCEPT
                  !["slot"] = detailRefinement_d_noHeader
              ] EXCEPT
                !["status"] = 0
            ] EXCEPT
              !["ownPV"] = detailRefinement_d_absent
          ] EXCEPT
            !["ownPC"] = detailRefinement_d_absent
        ] EXCEPT
          !["pv"] = detailRefinement_d_emptyRow
      ] EXCEPT
        !["pc"] = detailRefinement_d_emptyRow
    ] EXCEPT
      !["entry"] = detailRefinement_d_entry_2602
  ]

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_rowVotes(detailRefinement_d_n_2420, detailRefinement_d_k_2420) ==
  LET (*
    @type: (() => (Int -> Int));
  *)
  detailRefinement_d_row ==
    IF detailRefinement_d_k_2420 = detailRefinement_d_prevote
    THEN detailRefinement_d_n_2420["pv"]
    ELSE detailRefinement_d_n_2420["pc"]
  IN
  {
    (detailRefinement_d_vote(detailRefinement_d_p_2417, detailRefinement_d_n_2420[
      "round"
    ], detailRefinement_d_k_2420, (detailRefinement_d_row)[
      detailRefinement_d_p_2417
    ])):
      detailRefinement_d_p_2417 \in
        detailRefinement_d_rowOccupied((detailRefinement_d_row))
  }

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_recover(detailRefinement_d_p_4193) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_4193]
  IN
  detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_4193] =
            [
              [
                (detailRefinement_d_n) EXCEPT
                  !["pv"] =
                    [
                      (detailRefinement_d_emptyRow) EXCEPT
                        ![detailRefinement_d_p_4193] =
                          (detailRefinement_d_n)["ownPV"]
                    ]
              ] EXCEPT
                !["pc"] =
                  [
                    (detailRefinement_d_emptyRow) EXCEPT
                      ![detailRefinement_d_p_4193] =
                        (detailRefinement_d_n)["ownPC"]
                  ]
            ]
      ]
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Set(Int)) => Bool);
*)
detailRefinement_d_witness(detailRefinement_d_ss_2024) ==
  3 * detailRefinement_d_weight(detailRefinement_d_ss_2024)
    > detailRefinement_d_total

(*
  @type: (() => Set({ round: Int, salt: Int, value: Int, vr: Int }));
*)
detailRefinement_d_allFaultyHeaders ==
  (LET (*
    @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
  *)
  __QUINT_LAMBDA14(detailRefinement_d_hs_2530, detailRefinement_d_r_2530) ==
    (LET (*
      @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
    *)
    __QUINT_LAMBDA13(detailRefinement_d_vs_2528, detailRefinement_d_v_2528) ==
      detailRefinement_d_vs_2528
        \union detailRefinement_d_byzantineHeaders(detailRefinement_d_r_2530, detailRefinement_d_v_2528)
    IN
    ApaFoldSet(__QUINT_LAMBDA13, detailRefinement_d_hs_2530, (detailRefinement_d_VALUES)))
  IN
  ApaFoldSet(__QUINT_LAMBDA14, {}, {
    detailRefinement_d_r_2514 \in detailRefinement_d_rounds:
      detailRefinement_d_leader(detailRefinement_d_r_2514)
        \in detailRefinement_d_FAULTY
  }))

(*
  @type: (() => Set({ round: Int, salt: Int, value: Int, vr: Int }));
*)
slotUniverse == headerUniverse \union {(detailRefinement_d_noHeader)}

(*
  @type: ((Int, Int, Int) => Bool);
*)
detailRefinement_d_certificate(detailRefinement_d_r_2337, detailRefinement_d_k_2337,
detailRefinement_d_v_2337) ==
  detailRefinement_d_quorum((detailRefinement_d_tupleSigners(detailRefinement_d_signed,
  detailRefinement_d_r_2337, detailRefinement_d_k_2337, detailRefinement_d_v_2337)))

(*
  @type: (((Int -> Int), Int) => Bool);
*)
detailRefinement_d_rowQuorum(detailRefinement_d_row_2369, detailRefinement_d_v_2369) ==
  detailRefinement_d_quorum((detailRefinement_d_rowSigners(detailRefinement_d_row_2369,
  detailRefinement_d_v_2369)))

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_timeoutRound(detailRefinement_d_p_3830) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3830]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ (detailRefinement_d_n)["round"] < detailRefinement_d_MAX_ROUND
    /\ detailRefinement_d_quorum((detailRefinement_d_rowOccupied((detailRefinement_d_n)[
      "pc"
    ])))
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3830] =
            detailRefinement_d_enter((detailRefinement_d_n), ((detailRefinement_d_n)[
              "round"
            ]
              + 1), (detailRefinement_d_rowVotes((detailRefinement_d_n), (detailRefinement_d_precommit))))
      ]
    /\ detailRefinement_d_signed'
      := detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3830, ((detailRefinement_d_n)[
          "round"
        ]
          + 1), 0, (detailRefinement_d_nil)))}
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int, { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => Int);
*)
detailRefinement_d_jumpRound(detailRefinement_d_p_2754, detailRefinement_d_n_2754,
detailRefinement_d_packet_2754) ==
  LET (*
    @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  detailRefinement_d_choices ==
    detailRefinement_d_selected(detailRefinement_d_p_2754, detailRefinement_d_n_2754,
    detailRefinement_d_packet_2754)
  IN
  (LET (*
    @type: ((Int, Int) => Int);
  *)
  __QUINT_LAMBDA2(detailRefinement_d_a_2751, detailRefinement_d_b_2751) ==
    IF detailRefinement_d_a_2751 > detailRefinement_d_b_2751
    THEN detailRefinement_d_a_2751
    ELSE detailRefinement_d_b_2751
  IN
  ApaFoldSet(__QUINT_LAMBDA2, detailRefinement_d_n_2754["round"], {
    detailRefinement_d_r_2738 \in detailRefinement_d_rounds:
      detailRefinement_d_r_2738 > detailRefinement_d_n_2754["round"]
        /\ detailRefinement_d_witness({
          (detailRefinement_d_v_2734["signer"]):
            detailRefinement_d_v_2734 \in
              {
                detailRefinement_d_v_2728 \in detailRefinement_d_choices:
                  detailRefinement_d_v_2728["round"]
                    >= detailRefinement_d_r_2738
              }
        })
  }))

(*
  @type: ((Int, { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, { kind: Int, round: Int, signer: Int, value: Int }, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_mergeVote(detailRefinement_d_p_2887, detailRefinement_d_n_2887,
detailRefinement_d_v_2887, detailRefinement_d_packet_2887) ==
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_own ==
    IF detailRefinement_d_v_2887["kind"] = detailRefinement_d_prevote
    THEN detailRefinement_d_n_2887["ownPV"]
    ELSE detailRefinement_d_n_2887["ownPC"]
  IN
  LET (*
    @type: (() => (Int -> Int));
  *)
  detailRefinement_d_row ==
    IF detailRefinement_d_v_2887["kind"] = detailRefinement_d_prevote
    THEN detailRefinement_d_n_2887["pv"]
    ELSE detailRefinement_d_n_2887["pc"]
  IN
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_old ==
    (detailRefinement_d_row)[detailRefinement_d_v_2887["signer"]]
  IN
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_supported ==
    detailRefinement_d_quorum((detailRefinement_d_tupleSigners((detailRefinement_d_toSet(detailRefinement_d_packet_2887)),
    detailRefinement_d_v_2887["round"], detailRefinement_d_v_2887["kind"], detailRefinement_d_v_2887[
      "value"
    ])))
  IN
  IF (detailRefinement_d_v_2887["round"] /= detailRefinement_d_n_2887["round"]
      \/ detailRefinement_d_v_2887["kind"] = 0)
    \/ (detailRefinement_d_v_2887["signer"] = detailRefinement_d_p_2887
      /\ detailRefinement_d_own /= detailRefinement_d_absent)
  THEN detailRefinement_d_n_2887
  ELSE IF (detailRefinement_d_old /= detailRefinement_d_absent
      /\ detailRefinement_d_old /= detailRefinement_d_v_2887["value"])
    /\ ~detailRefinement_d_supported
  THEN detailRefinement_d_n_2887
  ELSE IF detailRefinement_d_v_2887["kind"] = detailRefinement_d_prevote
  THEN [
    detailRefinement_d_n_2887 EXCEPT
      !["pv"] =
        [
          detailRefinement_d_n_2887["pv"] EXCEPT
            ![detailRefinement_d_v_2887["signer"]] =
              detailRefinement_d_v_2887["value"]
        ]
  ]
  ELSE [
    detailRefinement_d_n_2887 EXCEPT
      !["pc"] =
        [
          detailRefinement_d_n_2887["pc"] EXCEPT
            ![detailRefinement_d_v_2887["signer"]] =
              detailRefinement_d_v_2887["value"]
        ]
  ]

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int }), Set({ round: Int, salt: Int, value: Int, vr: Int })) => Bool);
*)
typedAt(ns_328, ss_328, hs_328) ==
  DOMAIN ns_328 = correct
    /\ ss_328 \subseteq voteUniverse
    /\ hs_328 \subseteq headerUniverse
    /\ detailRefinement_d_allFaultyVotes \subseteq ss_328
    /\ detailRefinement_d_allFaultyHeaders \subseteq hs_328
    /\ (\A p_325 \in correct:
      LET (*
        @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
      *)
      n == ns_328[p_325]
      IN
      (n)["round"] \in rounds
        /\ (n)["phase"] \in { 0, 1, 2, 3 }
        /\ (n)["lockRound"] \in roundOrAbsent
        /\ (n)["lockValue"] \in values
        /\ (n)["validRound"] \in roundOrAbsent
        /\ (n)["validValue"] \in values
        /\ (n)["slot"] \in slotUniverse
        /\ (n)["pending"] \in slotUniverse
        /\ (n)["status"] \in { 0, 1, 2 }
        /\ (n)["pendingStatus"] \in { 0, 1, 2 }
        /\ (n)["decision"] \in values
        /\ (n)["ownPV"] \in rowValues
        /\ (n)["ownPC"] \in rowValues
        /\ DOMAIN ((n)["pv"]) = members
        /\ DOMAIN ((n)["pc"]) = members
        /\ (\A q_316 \in members:
          (n)["pv"][q_316] \in rowValues /\ (n)["pc"][q_316] \in rowValues)
        /\ (n)["entry"] \subseteq voteUniverse)

(*
  @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int, Int, Int) => Bool);
*)
cert(ss_177, r_177, k_177, v_177) ==
  3 * ((IF detailRefinement_d_vote(0, r_177, k_177, v_177) \in ss_177 THEN 3 ELSE 0)
     + (IF detailRefinement_d_vote(1, r_177, k_177, v_177) \in ss_177 THEN 3 ELSE 0)
     + (IF detailRefinement_d_vote(2, r_177, k_177, v_177) \in ss_177 THEN 1 ELSE 0)
     + (IF detailRefinement_d_vote(3, r_177, k_177, v_177) \in ss_177 THEN 1 ELSE 0)) > 16

(*
  @type: (({ lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) }, Int, Int) => Bool);
*)
kernelPolka(a_1218, r_1218, v_1218) ==
  detailRefinement_d_quorum({
    p_1215 \in members:
      <<p_1215, r_1218, v_1218>> \in a_1218["pv"]
  })

(*
  @type: ((Int, Int) => Bool);
*)
detailRefinement_d_publish(detailRefinement_d_p_3427, detailRefinement_d_v_3427) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3427]
  IN
  LET (*
    @type: (() => { round: Int, salt: Int, value: Int, vr: Int });
  *)
  detailRefinement_d_h ==
    IF (detailRefinement_d_n)["validRound"] = detailRefinement_d_absent
    THEN detailRefinement_d_header((detailRefinement_d_n)["round"], detailRefinement_d_v_3427,
    (detailRefinement_d_absent))
    ELSE detailRefinement_d_header((detailRefinement_d_n)["round"], (detailRefinement_d_n)[
      "validValue"
    ], (detailRefinement_d_n)["validRound"])
  IN
  (detailRefinement_d_n)["phase"] = detailRefinement_d_propose
    /\ detailRefinement_d_leader((detailRefinement_d_n)["round"])
      = detailRefinement_d_p_3427
    /\ (detailRefinement_d_n)["ownPV"] = detailRefinement_d_absent
    /\ (detailRefinement_d_h)["value"] \in detailRefinement_d_VALID
    /\ ~(\E detailRefinement_d_x_3376 \in detailRefinement_d_headers:
      detailRefinement_d_x_3376["round"] = (detailRefinement_d_n)["round"])
    /\ ((detailRefinement_d_n)["validRound"] = detailRefinement_d_absent
      \/ detailRefinement_d_certificate((detailRefinement_d_n)["validRound"], (detailRefinement_d_prevote),
      (detailRefinement_d_h)["value"]))
    /\ detailRefinement_d_headers'
      := detailRefinement_d_headers \union {(detailRefinement_d_h)}
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3427] =
            [
              [
                [
                  [
                    (detailRefinement_d_n) EXCEPT
                      !["slot"] = detailRefinement_d_h
                  ] EXCEPT
                    !["hasSlot"] = TRUE
                ] EXCEPT
                  !["status"] = 1
              ] EXCEPT
                !["justified"] = (detailRefinement_d_h)["vr"] >= 0
            ]
      ]

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_polka(detailRefinement_d_p_3720) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3720]
  IN
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_locks ==
    (detailRefinement_d_n)["phase"] = detailRefinement_d_prevote
  IN
  (detailRefinement_d_n)["phase"]
      \in { (detailRefinement_d_prevote), (detailRefinement_d_precommit) }
    /\ (detailRefinement_d_n)["hasSlot"]
    /\ (detailRefinement_d_n)["status"] = 1
    /\ detailRefinement_d_rowQuorum((detailRefinement_d_n)["pv"], (detailRefinement_d_n)[
      "slot"
    ][
      "value"
    ])
    /\ (detailRefinement_d_n)["validRound"] /= (detailRefinement_d_n)["round"]
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3720] =
            [
              [
                [
                  [
                    [
                      [
                        [
                          (detailRefinement_d_n) EXCEPT
                            !["validRound"] = (detailRefinement_d_n)["round"]
                        ] EXCEPT
                          !["validValue"] =
                            (detailRefinement_d_n)["slot"]["value"]
                      ] EXCEPT
                        !["lockRound"] =
                          IF detailRefinement_d_locks
                          THEN (detailRefinement_d_n)["round"]
                          ELSE (detailRefinement_d_n)["lockRound"]
                    ] EXCEPT
                      !["lockValue"] =
                        IF detailRefinement_d_locks
                        THEN (detailRefinement_d_n)["slot"]["value"]
                        ELSE (detailRefinement_d_n)["lockValue"]
                  ] EXCEPT
                    !["phase"] = detailRefinement_d_precommit
                ] EXCEPT
                  !["ownPC"] =
                    IF detailRefinement_d_locks
                    THEN (detailRefinement_d_n)["slot"]["value"]
                    ELSE (detailRefinement_d_n)["ownPC"]
              ] EXCEPT
                !["pc"] =
                  IF detailRefinement_d_locks
                  THEN [
                    (detailRefinement_d_n)["pc"] EXCEPT
                      ![detailRefinement_d_p_3720] =
                        (detailRefinement_d_n)["slot"]["value"]
                  ]
                  ELSE (detailRefinement_d_n)["pc"]
            ]
      ]
    /\ detailRefinement_d_signed'
      := (IF detailRefinement_d_locks
      THEN detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3720, (detailRefinement_d_n)[
          "round"
        ], (detailRefinement_d_precommit), (detailRefinement_d_n)["slot"][
          "value"
        ]))}
      ELSE detailRefinement_d_signed)
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_pinRow(detailRefinement_d_p_3885) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3885]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ ~((detailRefinement_d_n)["hasPending"])
    /\ (detailRefinement_d_n)["hasSlot"]
    /\ detailRefinement_d_rowQuorum((detailRefinement_d_n)["pc"], (detailRefinement_d_n)[
      "slot"
    ][
      "value"
    ])
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3885] =
            [
              [
                [
                  (detailRefinement_d_n) EXCEPT
                    !["pending"] = (detailRefinement_d_n)["slot"]
                ] EXCEPT
                  !["hasPending"] = TRUE
              ] EXCEPT
                !["pendingStatus"] = (detailRefinement_d_n)["status"]
            ]
      ]
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int, { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_mergePacket(detailRefinement_d_p_2938, detailRefinement_d_n_2938,
detailRefinement_d_packet_2938) ==
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_r ==
    detailRefinement_d_jumpRound(detailRefinement_d_p_2938, detailRefinement_d_n_2938,
    detailRefinement_d_packet_2938)
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_afterJump ==
    IF detailRefinement_d_r > detailRefinement_d_n_2938["round"]
    THEN detailRefinement_d_enter(detailRefinement_d_n_2938, (detailRefinement_d_r),
    {
      detailRefinement_d_v_2919 \in
        detailRefinement_d_selected(detailRefinement_d_p_2938, detailRefinement_d_n_2938,
        detailRefinement_d_packet_2938):
        detailRefinement_d_v_2919["round"] >= detailRefinement_d_r
    })
    ELSE detailRefinement_d_n_2938
  IN
  (LET (*
    @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, { kind: Int, round: Int, signer: Int, value: Int }) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  __QUINT_LAMBDA3(detailRefinement_d_state_2934, detailRefinement_d_v_2934) ==
    detailRefinement_d_mergeVote(detailRefinement_d_p_2938, detailRefinement_d_state_2934,
    detailRefinement_d_v_2934, detailRefinement_d_packet_2938)
  IN
  ApaFoldSeqLeft(__QUINT_LAMBDA3, (detailRefinement_d_afterJump), detailRefinement_d_packet_2938))

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Int) => Bool);
*)
detailRefinement_d_supportedValue(detailRefinement_d_n_2956, detailRefinement_d_v_2956) ==
  detailRefinement_d_rowQuorum(detailRefinement_d_n_2956["pv"], detailRefinement_d_v_2956)
    \/ detailRefinement_d_rowQuorum(detailRefinement_d_n_2956["pc"], detailRefinement_d_v_2956)

(*
  @type: ((Int, { round: Int, salt: Int, value: Int, vr: Int }, Int) => Bool);
*)
detailRefinement_d_receiveDecision(detailRefinement_d_p_3970, detailRefinement_d_h_3970,
detailRefinement_d_status_3970) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3970]
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_updated ==
    IF (detailRefinement_d_n)["hasPending"]
    THEN [
      (detailRefinement_d_n) EXCEPT
        !["pendingStatus"] =
          IF detailRefinement_d_status_3970 = 1
            /\ (detailRefinement_d_n)["pending"]["value"]
              = detailRefinement_d_h_3970["value"]
          THEN 1
          ELSE (detailRefinement_d_n)["pendingStatus"]
    ]
    ELSE [
      [
        [
          (detailRefinement_d_n) EXCEPT
            !["pending"] = detailRefinement_d_h_3970
        ] EXCEPT
          !["hasPending"] = TRUE
      ] EXCEPT
        !["pendingStatus"] = detailRefinement_d_status_3970
    ]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ detailRefinement_d_h_3970 \in detailRefinement_d_headers
    /\ detailRefinement_d_certificate(detailRefinement_d_h_3970["round"], (detailRefinement_d_precommit),
    detailRefinement_d_h_3970["value"])
    /\ detailRefinement_d_verdictOK(detailRefinement_d_h_3970["value"], detailRefinement_d_status_3970)
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3970] = detailRefinement_d_updated
      ]
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int }), Set({ round: Int, salt: Int, value: Int, vr: Int })) => Bool);
*)
structuralAt(ns_742, ss_742, hs_742) ==
  (\A p \in correct: \A r \in rounds: \A k \in {1, 2}:
    \A v \in values: \A w \in values:
      (detailRefinement_d_vote(p, r, k, v) \in ss_742 /\
       detailRefinement_d_vote(p, r, k, w) \in ss_742) => v = w)
    /\ (\A p_739 \in correct:
      LET (*
        @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
      *)
      n == ns_742[p_739]
      IN
      (\A v_408 \in { v_398 \in ss_742: v_398["signer"] = p_739 }:
          v_408["round"] <= (n)["round"])
        /\ (\A v_443 \in values:
          (detailRefinement_d_vote(p_739, (n)["round"], 1, v_443) \in ss_742)
              = ((n)["ownPV"] = v_443)
            /\ (detailRefinement_d_vote(p_739, (n)["round"], 2, v_443)
              \in ss_742)
              = ((n)["ownPC"] = v_443))
        /\ ((n)["ownPC"] /= -1 => (n)["ownPV"] /= -1)
        /\ ((n)["phase"] = 0 => (n)["ownPV"] = -1 /\ (n)["ownPC"] = -1)
        /\ ((n)["phase"] = 1 => (n)["ownPV"] /= -1 /\ (n)["ownPC"] = -1)
        /\ ((n)["phase"] = 2 => (n)["ownPV"] /= -1 /\ (n)["ownPC"] /= -1)
        /\ ((n)["validRound"] = (n)["round"] => (n)["phase"] \in { 2, 3 })
        /\ detailRefinement_d_rowVotes((n), 1)
          \union detailRefinement_d_rowVotes((n), 2)
          \subseteq ss_742
        /\ (n)["lockRound"] <= (n)["validRound"]
        /\ (n)["validRound"] <= (n)["round"]
        /\ ((n)["lockRound"] = -1) = ((n)["lockValue"] = 0)
        /\ ((n)["validRound"] = -1) = ((n)["validValue"] = 0)
        /\ ((n)["validRound"] /= -1
          => cert(ss_742, (n)["validRound"], 1, (n)["validValue"]))
        /\ ((n)["lockRound"] /= -1
          => cert(ss_742, (n)["lockRound"], 1, (n)["lockValue"]))
        /\ ((n)["ownPC"] > 0
          => (n)["lockRound"] = (n)["round"] /\ (n)["lockValue"] = (n)["ownPC"])
        /\ ((n)["hasSlot"]
          => (n)["slot"]["round"] = (n)["round"] /\ (n)["slot"] \in hs_742)
        /\ ((n)["justified"]
          => ((n)["hasSlot"] /\ (n)["slot"]["vr"] >= 0)
            /\ cert(ss_742, (n)["slot"]["vr"], 1, (n)["slot"]["value"]))
        /\ ((n)["hasPending"]
          => (n)["pending"] \in hs_742
            /\ cert(ss_742, (n)["pending"]["round"], 2, (n)["pending"]["value"]))
        /\ ((n)["phase"] = 3) = ((n)["decision"] /= 0)
        /\ ((n)["decision"] /= 0
          => ((n)["hasPending"] /\ (n)["pendingStatus"] = 1)
            /\ (n)["decision"] = (n)["pending"]["value"]))

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int }), Set({ round: Int, salt: Int, value: Int, vr: Int })) => Bool);
*)
DRReferenceStructure(ns_742, ss_742, hs_742) ==
  (\A p_383 \in correct:
      \A r_381 \in rounds:
        \A k_379 \in { 1, 2 }:
          Cardinality({
            (v_374["value"]):
              v_374 \in
                {
                  v_368 \in ss_742:
                    (v_368["signer"] = p_383 /\ v_368["round"] = r_381)
                      /\ v_368["kind"] = k_379
                }
          })
            <= 1)
    /\ (\A p_739 \in correct:
      LET (*
        @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
      *)
      n == ns_742[p_739]
      IN
      (\A v_408 \in { v_398 \in ss_742: v_398["signer"] = p_739 }:
          v_408["round"] <= (n)["round"])
        /\ (\A v_443 \in values:
          (detailRefinement_d_vote(p_739, (n)["round"], 1, v_443) \in ss_742)
              = ((n)["ownPV"] = v_443)
            /\ (detailRefinement_d_vote(p_739, (n)["round"], 2, v_443)
              \in ss_742)
              = ((n)["ownPC"] = v_443))
        /\ ((n)["ownPC"] /= -1 => (n)["ownPV"] /= -1)
        /\ ((n)["phase"] = 0 => (n)["ownPV"] = -1 /\ (n)["ownPC"] = -1)
        /\ ((n)["phase"] = 1 => (n)["ownPV"] /= -1 /\ (n)["ownPC"] = -1)
        /\ ((n)["phase"] = 2 => (n)["ownPV"] /= -1 /\ (n)["ownPC"] /= -1)
        /\ ((n)["validRound"] = (n)["round"] => (n)["phase"] \in { 2, 3 })
        /\ detailRefinement_d_rowVotes((n), 1)
          \union detailRefinement_d_rowVotes((n), 2)
          \subseteq ss_742
        /\ (n)["lockRound"] <= (n)["validRound"]
        /\ (n)["validRound"] <= (n)["round"]
        /\ ((n)["lockRound"] = -1) = ((n)["lockValue"] = 0)
        /\ ((n)["validRound"] = -1) = ((n)["validValue"] = 0)
        /\ ((n)["validRound"] /= -1
          => cert(ss_742, (n)["validRound"], 1, (n)["validValue"]))
        /\ ((n)["lockRound"] /= -1
          => cert(ss_742, (n)["lockRound"], 1, (n)["lockValue"]))
        /\ ((n)["ownPC"] > 0
          => (n)["lockRound"] = (n)["round"] /\ (n)["lockValue"] = (n)["ownPC"])
        /\ ((n)["hasSlot"]
          => (n)["slot"]["round"] = (n)["round"] /\ (n)["slot"] \in hs_742)
        /\ ((n)["justified"]
          => ((n)["hasSlot"] /\ (n)["slot"]["vr"] >= 0)
            /\ cert(ss_742, (n)["slot"]["vr"], 1, (n)["slot"]["value"]))
        /\ ((n)["hasPending"]
          => (n)["pending"] \in hs_742
            /\ cert(ss_742, (n)["pending"]["round"], 2, (n)["pending"]["value"]))
        /\ ((n)["phase"] = 3) = ((n)["decision"] /= 0)
        /\ ((n)["decision"] /= 0
          => ((n)["hasPending"] /\ (n)["pendingStatus"] = 1)
            /\ (n)["decision"] = (n)["pending"]["value"]))

(*
  @type: (({ lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) }, { lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) }) => Bool);
*)
kernelNext(a_1438, b_1438) ==
  b_1438 = a_1438
    \/ (\E p_1276 \in correct:
      \E r_1274 \in rounds:
        r_1274 > a_1438["round"][p_1276]
          /\ b_1438
            = [
              a_1438 EXCEPT
                !["round"] = [ a_1438["round"] EXCEPT ![p_1276] = r_1274 ]
            ])
    \/ (\E p_1354 \in correct:
      \E v_1352 \in values:
        LET (*@type: (() => Int); *) r == a_1438["round"][p_1354] IN
        ~(kernelVoted(a_1438["pv"], p_1354, (r)))
          /\ (((v_1352 = 0 \/ a_1438["lockRound"][p_1354] = -1)
              \/ a_1438["lockId"][p_1354] = v_1352)
            \/ (\E vr_1333 \in rounds:
              (vr_1333 < r /\ a_1438["lockRound"][p_1354] <= vr_1333)
                /\ kernelPolka(a_1438, vr_1333, v_1352)))
          /\ b_1438
            = [
              a_1438 EXCEPT
                !["pv"] = a_1438["pv"] \union {<<p_1354, (r), v_1352>>}
            ])
    \/ (\E p_1435 \in correct:
      \E v_1433 \in values:
        LET (*@type: (() => Int); *) r == a_1438["round"][p_1435] IN
        kernelVoted(a_1438["pv"], p_1435, (r))
          /\ ~(kernelVoted(a_1438["pc"], p_1435, (r)))
          /\ (v_1433 = 0 \/ kernelPolka(a_1438, (r), v_1433))
          /\ b_1438
            = [
              [
                [
                  a_1438 EXCEPT
                    !["pc"] = a_1438["pc"] \union {<<p_1435, (r), v_1433>>}
                ] EXCEPT
                  !["lockRound"] =
                    IF v_1433 = 0
                    THEN a_1438["lockRound"]
                    ELSE [ a_1438["lockRound"] EXCEPT ![p_1435] = r ]
              ] EXCEPT
                !["lockId"] =
                  IF v_1433 = 0
                  THEN a_1438["lockId"]
                  ELSE [ a_1438["lockId"] EXCEPT ![p_1435] = v_1433 ]
            ])

(*
  @type: (() => Bool);
*)
decisions ==
  \A p_1490 \in correct:
    LET (*
      @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
    *)
    n == detailRefinement_d_nodes[p_1490]
    IN
    (n)["decision"] /= 0
      => (((n)["hasPending"] /\ (n)["pendingStatus"] = 1)
          /\ (n)["decision"] = (n)["pending"]["value"])
        /\ cert(detailRefinement_d_signed, (n)["pending"]["round"], 2, (n)[
          "decision"
        ])

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, { round: Int, salt: Int, value: Int, vr: Int }, Bool, Bool, Int) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_mergeHeader(detailRefinement_d_n_3062, detailRefinement_d_h_3062,
detailRefinement_d_present_3062, detailRefinement_d_formA_3062, detailRefinement_d_status_3062) ==
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_replace ==
    (~(detailRefinement_d_n_3062["hasSlot"])
        \/ detailRefinement_d_n_3062["slot"] = detailRefinement_d_h_3062)
      \/ (detailRefinement_d_supportedValue(detailRefinement_d_n_3062, detailRefinement_d_h_3062[
          "value"
        ])
        /\ ~(detailRefinement_d_supportedValue(detailRefinement_d_n_3062, detailRefinement_d_n_3062[
          "slot"
        ][
          "value"
        ])))
  IN
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_accept ==
    (detailRefinement_d_present_3062
        /\ detailRefinement_d_h_3062["round"]
          = detailRefinement_d_n_3062["round"])
      /\ detailRefinement_d_replace
  IN
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_exact ==
    detailRefinement_d_n_3062["hasSlot"]
      /\ detailRefinement_d_n_3062["slot"] = detailRefinement_d_h_3062
  IN
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_oldStatus ==
    IF detailRefinement_d_exact THEN detailRefinement_d_n_3062["status"] ELSE 0
  IN
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_resolved ==
    IF detailRefinement_d_status_3062 = 1 \/ detailRefinement_d_oldStatus = 0
    THEN detailRefinement_d_status_3062
    ELSE detailRefinement_d_oldStatus
  IN
  IF detailRefinement_d_accept
  THEN [
    [
      [
        [
          detailRefinement_d_n_3062 EXCEPT
            !["slot"] = detailRefinement_d_h_3062
        ] EXCEPT
          !["hasSlot"] = TRUE
      ] EXCEPT
        !["status"] = detailRefinement_d_resolved
    ] EXCEPT
      !["justified"] =
        (detailRefinement_d_exact /\ detailRefinement_d_n_3062["justified"])
          \/ detailRefinement_d_formA_3062
  ]
  ELSE detailRefinement_d_n_3062

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int }), Set({ round: Int, salt: Int, value: Int, vr: Int })) => Bool);
*)
invAt(ns_764, ss_764, hs_764) ==
  typedAt(ns_764, ss_764, hs_764) /\ structuralAt(ns_764, ss_764, hs_764)

(*
  @type: (() => Bool);
*)
projection ==
  kernelNext(beforeKernel, (project(detailRefinement_d_nodes, detailRefinement_d_signed)))

(*
  @type: ((Int, Seq({ kind: Int, round: Int, signer: Int, value: Int }), { round: Int, salt: Int, value: Int, vr: Int }, Bool, Bool, Int) => Bool);
*)
detailRefinement_d_receive(detailRefinement_d_p_3209, detailRefinement_d_packet_3209,
detailRefinement_d_h_3209, detailRefinement_d_present_3209, detailRefinement_d_formA_3209,
detailRefinement_d_status_3209) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3209]
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_merged ==
    detailRefinement_d_mergePacket(detailRefinement_d_p_3209, (detailRefinement_d_n),
    detailRefinement_d_packet_3209)
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_bodyResolved ==
    IF ((detailRefinement_d_present_3209 /\ detailRefinement_d_status_3209 = 1)
        /\ (detailRefinement_d_merged)["hasPending"])
      /\ (detailRefinement_d_merged)["pending"]["value"]
        = detailRefinement_d_h_3209["value"]
    THEN [ (detailRefinement_d_merged) EXCEPT !["pendingStatus"] = 1 ]
    ELSE detailRefinement_d_merged
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_updated ==
    detailRefinement_d_mergeHeader((detailRefinement_d_bodyResolved), detailRefinement_d_h_3209,
    detailRefinement_d_present_3209, detailRefinement_d_formA_3209, detailRefinement_d_status_3209)
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ Len(detailRefinement_d_packet_3209)
      <= 4 + 1
    /\ (\A detailRefinement_d_v_3138 \in detailRefinement_d_toSet(detailRefinement_d_packet_3209):
      detailRefinement_d_v_3138 \in detailRefinement_d_signed)
    /\ (~detailRefinement_d_present_3209
      \/ (detailRefinement_d_h_3209 \in detailRefinement_d_headers
        /\ detailRefinement_d_verdictOK(detailRefinement_d_h_3209["value"], detailRefinement_d_status_3209)))
    /\ (~detailRefinement_d_formA_3209
      \/ ((detailRefinement_d_present_3209
          /\ detailRefinement_d_h_3209["vr"] >= 0)
        /\ detailRefinement_d_quorum((detailRefinement_d_tupleSigners((detailRefinement_d_toSet(detailRefinement_d_packet_3209)),
        detailRefinement_d_h_3209["vr"], (detailRefinement_d_prevote), detailRefinement_d_h_3209[
          "value"
        ])))))
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3209] = detailRefinement_d_updated
      ]
    /\ detailRefinement_d_signed'
      := (IF (detailRefinement_d_updated)["round"]
        > (detailRefinement_d_n)["round"]
      THEN detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3209, (detailRefinement_d_updated)[
          "round"
        ], 0, (detailRefinement_d_nil)))}
      ELSE detailRefinement_d_signed)
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: (() => Bool);
*)
inv ==
  invAt(detailRefinement_d_nodes, detailRefinement_d_signed, detailRefinement_d_headers)

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int }), Set({ round: Int, salt: Int, value: Int, vr: Int })) => Bool);
*)
DRStructuralCore(ns_742, ss_742, hs_742) ==
  (\A p_739 \in correct:
      LET (*
        @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
      *)
      n == ns_742[p_739]
      IN
      (\A v_408 \in { v_398 \in ss_742: v_398["signer"] = p_739 }:
          v_408["round"] <= (n)["round"])
        /\ (\A v_443 \in values:
          (detailRefinement_d_vote(p_739, (n)["round"], 1, v_443) \in ss_742)
              = ((n)["ownPV"] = v_443)
            /\ (detailRefinement_d_vote(p_739, (n)["round"], 2, v_443)
              \in ss_742)
              = ((n)["ownPC"] = v_443))
        /\ ((n)["ownPC"] /= -1 => (n)["ownPV"] /= -1)
        /\ ((n)["phase"] = 0 => (n)["ownPV"] = -1 /\ (n)["ownPC"] = -1)
        /\ ((n)["phase"] = 1 => (n)["ownPV"] /= -1 /\ (n)["ownPC"] = -1)
        /\ ((n)["phase"] = 2 => (n)["ownPV"] /= -1 /\ (n)["ownPC"] /= -1)
        /\ ((n)["validRound"] = (n)["round"] => (n)["phase"] \in { 2, 3 })
        /\ detailRefinement_d_rowVotes((n), 1)
          \union detailRefinement_d_rowVotes((n), 2)
          \subseteq ss_742
        /\ (n)["lockRound"] <= (n)["validRound"]
        /\ (n)["validRound"] <= (n)["round"]
        /\ ((n)["lockRound"] = -1) = ((n)["lockValue"] = 0)
        /\ ((n)["validRound"] = -1) = ((n)["validValue"] = 0)
        /\ ((n)["validRound"] /= -1
          => cert(ss_742, (n)["validRound"], 1, (n)["validValue"]))
        /\ ((n)["lockRound"] /= -1
          => cert(ss_742, (n)["lockRound"], 1, (n)["lockValue"]))
        /\ ((n)["ownPC"] > 0
          => (n)["lockRound"] = (n)["round"] /\ (n)["lockValue"] = (n)["ownPC"])
        /\ ((n)["hasSlot"]
          => (n)["slot"]["round"] = (n)["round"] /\ (n)["slot"] \in hs_742)
        /\ ((n)["justified"]
          => ((n)["hasSlot"] /\ (n)["slot"]["vr"] >= 0)
            /\ cert(ss_742, (n)["slot"]["vr"], 1, (n)["slot"]["value"]))
        /\ ((n)["hasPending"]
          => (n)["pending"] \in hs_742
            /\ cert(ss_742, (n)["pending"]["round"], 2, (n)["pending"]["value"]))
        /\ ((n)["phase"] = 3) = ((n)["decision"] /= 0)
        /\ ((n)["decision"] /= 0
          => ((n)["hasPending"] /\ (n)["pendingStatus"] = 1)
            /\ (n)["decision"] = (n)["pending"]["value"]))

(*
  @type: (() => Bool);
*)
arbitraryInit ==
  \E rs \in [(correct) -> (rounds)]:
    \E phases \in [(correct) -> { 0, 1, 2, 3 }]:
      \E lrs \in [(correct) -> (roundOrAbsent)]:
        \E lvs \in [(correct) -> (values)]:
          \E vrs \in [(correct) -> (roundOrAbsent)]:
            \E vvs \in [(correct) -> (values)]:
              \E slots \in [(correct) -> (slotUniverse)]:
                \E hasSlots \in [(correct) -> { FALSE, TRUE }]:
                  \E justifieds \in [(correct) -> { FALSE, TRUE }]:
                    \E statuses \in [(correct) -> { 0, 1, 2 }]:
                      \E pendings \in [(correct) -> (slotUniverse)]:
                        \E hasPendings \in [(correct) -> { FALSE, TRUE }]:
                          \E pendingStatuses \in [(correct) -> { 0, 1, 2 }]:
                            \E decisions_1075 \in [(correct) -> (values)]:
                              \E ownPVs \in [(correct) -> (rowValues)]:
                                \E ownPCs \in [(correct) -> (rowValues)]:
                                  \E pvs \in [(correct \X members)
                                    -> (rowValues)]:
                                    \E pcs \in [(correct \X members)
                                      -> (rowValues)]:
                                      \E __drEntry0 \in SUBSET voteUniverse:
                                      \E __drEntry1 \in SUBSET voteUniverse:
                                        \E __drEnter \in SUBSET (correct \X rounds):
                                          \E __drChoices \in [(correct \X rounds \X {1, 2}) -> rowValues]:
                                            LET (* @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int })); *)
                                            ss == detailRefinement_d_allFaultyVotes
                                              \union {detailRefinement_d_vote(e[1], e[2], 0, 0): e \in __drEnter}
                                              \union {detailRefinement_d_vote(t[1], t[2], t[3], __drChoices[t]):
                                                t \in {u \in (correct \X rounds \X {1, 2}): __drChoices[u] # -1}}
                                            IN
                                          \E hs \in SUBSET headerUniverse:
                                            LET (*
                                              @type: (() => (Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }));
                                            *)
                                            ns ==
                                              [
                                                p_1045 \in correct |->
                                                  [round |-> rs[p_1045],
                                                    phase |-> phases[p_1045],
                                                    lockRound |-> lrs[p_1045],
                                                    lockValue |-> lvs[p_1045],
                                                    validRound |-> vrs[p_1045],
                                                    validValue |-> vvs[p_1045],
                                                    slot |-> slots[p_1045],
                                                    hasSlot |-> hasSlots[p_1045],
                                                    justified |->
                                                      justifieds[p_1045],
                                                    status |-> statuses[p_1045],
                                                    pending |-> pendings[p_1045],
                                                    hasPending |->
                                                      hasPendings[p_1045],
                                                    pendingStatus |->
                                                      pendingStatuses[p_1045],
                                                    decision |->
                                                      decisions_1075[p_1045],
                                                    ownPV |-> ownPVs[p_1045],
                                                    ownPC |-> ownPCs[p_1045],
                                                    pv |->
                                                      [
                                                        q_1015 \in members |->
                                                          pvs[
                                                            <<p_1045, q_1015>>
                                                          ]
                                                      ],
                                                    pc |->
                                                      [
                                                        q_1025 \in members |->
                                                          pcs[
                                                            <<p_1045, q_1025>>
                                                          ]
                                                      ],
                                                    entry |-> IF p_1045 = 0 THEN __drEntry0 ELSE __drEntry1]
                                              ]
                                            IN
                                            DRStructuralCore((ns), ss, hs)
                                              /\ detailRefinement_d_nodes = ns
                                              /\ detailRefinement_d_signed = ss
                                              /\ detailRefinement_d_headers = hs
                                              /\ beforeKernel
                                                = project((ns), ss)

(*
  @type: ((Int, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => Bool);
*)
detailRefinement_d_receiveVotes(detailRefinement_d_p_3224, detailRefinement_d_vs_3224) ==
  detailRefinement_d_receive(detailRefinement_d_p_3224, detailRefinement_d_vs_3224,
  (detailRefinement_d_noHeader), FALSE, FALSE, 0)

(*
  @type: ((Int, { round: Int, salt: Int, value: Int, vr: Int }, Bool, Int) => Bool);
*)
detailRefinement_d_deliverHeader(detailRefinement_d_p_3315, detailRefinement_d_h_3315,
detailRefinement_d_formA_3315, detailRefinement_d_status_3315) ==
  LET (*
    @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  detailRefinement_d_vs ==
    IF detailRefinement_d_formA_3315
    THEN {
      detailRefinement_d_x_3301 \in detailRefinement_d_signed:
        (detailRefinement_d_x_3301["round"] = detailRefinement_d_h_3315["vr"]
            /\ detailRefinement_d_x_3301["kind"] = detailRefinement_d_prevote)
          /\ detailRefinement_d_x_3301["value"]
            = detailRefinement_d_h_3315["value"]
    }
    ELSE {}
  IN
  detailRefinement_d_receive(detailRefinement_d_p_3315, (detailRefinement_d_toList((detailRefinement_d_vs))),
  detailRefinement_d_h_3315, TRUE, detailRefinement_d_formA_3315, detailRefinement_d_status_3315)

(*
  @type: (() => Bool);
*)
detailRefinement_d_arbitraryFrame ==
  \E detailRefinement_d_p \in {
    detailRefinement_d_p_4321 \in detailRefinement_d_correct:
      detailRefinement_d_nodes[detailRefinement_d_p_4321]["phase"]
        /= detailRefinement_d_decided
  }:
    \E detailRefinement_d_a \in detailRefinement_d_signed:
      \E detailRefinement_d_b \in detailRefinement_d_signed:
        \E detailRefinement_d_c \in detailRefinement_d_signed:
          \E detailRefinement_d_d \in detailRefinement_d_signed:
            \E detailRefinement_d_e \in detailRefinement_d_signed:
              \E detailRefinement_d_len \in 0
                .. 4 + 1:
                \E detailRefinement_d_h \in detailRefinement_d_headers
                  \union {(detailRefinement_d_noHeader)}:
                  \E detailRefinement_d_present \in { FALSE, TRUE }:
                    \E detailRefinement_d_formA \in { FALSE, TRUE }:
                      \E detailRefinement_d_status \in { 0, 1, 2 }:
                        4 <= 4
                          /\ detailRefinement_d_receive(detailRefinement_d_p, (SubSeq(<<
                            detailRefinement_d_a, detailRefinement_d_b, detailRefinement_d_c,
                            detailRefinement_d_d, detailRefinement_d_e
                          >>, (0 + 1), detailRefinement_d_len)), detailRefinement_d_h,
                          detailRefinement_d_present, detailRefinement_d_formA, detailRefinement_d_status)

(*
  @type: (() => Bool);
*)
proof == (inv /\ projection) /\ decisions

(*
  @type: (() => Bool);
*)
optimizedInit == arbitraryInit /\ didStep = FALSE

(*
  @type: ((Int, Int, Int, Int) => Bool);
*)
detailRefinement_d_deliverCertificate(detailRefinement_d_p_3266, detailRefinement_d_r_3266,
detailRefinement_d_k_3266, detailRefinement_d_v_3266) ==
  LET (*
    @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  detailRefinement_d_vs ==
    {
      detailRefinement_d_x_3249 \in detailRefinement_d_signed:
        (detailRefinement_d_x_3249["round"] = detailRefinement_d_r_3266
            /\ detailRefinement_d_x_3249["kind"] = detailRefinement_d_k_3266)
          /\ detailRefinement_d_x_3249["value"] = detailRefinement_d_v_3266
    }
  IN
  detailRefinement_d_quorum({
      (detailRefinement_d_x_3257["signer"]):
        detailRefinement_d_x_3257 \in detailRefinement_d_vs
    })
    /\ detailRefinement_d_receiveVotes(detailRefinement_d_p_3266, (detailRefinement_d_toList((detailRefinement_d_vs))))

(*
  @type: (() => Bool);
*)
optimizedProof == (IF didStep THEN proof ELSE TRUE) = TRUE

(*
  @type: (() => Bool);
*)
q_init == optimizedInit

(*
  @type: (() => Bool);
*)
detailRefinement_d_step ==
  \E detailRefinement_d_p \in detailRefinement_d_correct:
    \E detailRefinement_d_r \in detailRefinement_d_rounds:
      \E detailRefinement_d_k \in { (detailRefinement_d_prevote),
        (detailRefinement_d_precommit) }:
        \E detailRefinement_d_v \in detailRefinement_d_VALUES
          \union {(detailRefinement_d_nil)}:
          \E detailRefinement_d_status \in { 0, 1, 2 }:
            detailRefinement_d_publish(detailRefinement_d_p, detailRefinement_d_v)
              \/ detailRefinement_d_castPV(detailRefinement_d_p, FALSE)
              \/ detailRefinement_d_castPV(detailRefinement_d_p, TRUE)
              \/ detailRefinement_d_polka(detailRefinement_d_p)
              \/ detailRefinement_d_nilPC(detailRefinement_d_p)
              \/ detailRefinement_d_timeoutRound(detailRefinement_d_p)
              \/ detailRefinement_d_pinRow(detailRefinement_d_p)
              \/ detailRefinement_d_decide(detailRefinement_d_p)
              \/ detailRefinement_d_recover(detailRefinement_d_p)
              \/ detailRefinement_d_validate(detailRefinement_d_p, detailRefinement_d_status)
              \/ detailRefinement_d_validatePending(detailRefinement_d_p, detailRefinement_d_status)
              \/ detailRefinement_d_deliverCertificate(detailRefinement_d_p, detailRefinement_d_r,
              detailRefinement_d_k, detailRefinement_d_v)
              \/ (\E detailRefinement_d_x \in detailRefinement_d_signed:
                detailRefinement_d_receiveVotes(detailRefinement_d_p, <<
                  detailRefinement_d_x
                >>))
              \/ (\E detailRefinement_d_q \in detailRefinement_d_correct:
                detailRefinement_d_receiveVotes(detailRefinement_d_p, (detailRefinement_d_toList((detailRefinement_d_rowVotes(detailRefinement_d_nodes[
                  detailRefinement_d_q
                ], detailRefinement_d_k))))))
              \/ (\E detailRefinement_d_h \in detailRefinement_d_headers:
                \E detailRefinement_d_formA \in { FALSE, TRUE }:
                  detailRefinement_d_deliverHeader(detailRefinement_d_p, detailRefinement_d_h,
                  detailRefinement_d_formA, detailRefinement_d_status))
              \/ (\E detailRefinement_d_h \in detailRefinement_d_headers:
                detailRefinement_d_receiveDecision(detailRefinement_d_p, detailRefinement_d_h,
                detailRefinement_d_status))
              \/ detailRefinement_d_stutter

(*
  @type: (() => Bool);
*)
q_inv == optimizedProof

(*
  @type: (() => Bool);
*)
detailRefinement_d_fullStep ==
  detailRefinement_d_step \/ detailRefinement_d_arbitraryFrame

(*
  @type: (() => Bool);
*)
step == capture /\ detailRefinement_d_fullStep

(*
  @type: (() => Bool);
*)
optimizedStep == step /\ didStep' := TRUE

(*
  @type: (() => Bool);
*)
q_step == optimizedStep


\* Additive action/conjunct decomposition; original definitions unchanged.

DRPublish ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: \E v \in values: detailRefinement_d_publish(p, v))

DRPVReady ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: detailRefinement_d_castPV(p, FALSE))

DRPVTimeout ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: detailRefinement_d_castPV(p, TRUE))

DRPolka ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: detailRefinement_d_polka(p))

DRNilPC ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: detailRefinement_d_nilPC(p))

DRTimeoutRound ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: detailRefinement_d_timeoutRound(p))

DRPinRow ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: detailRefinement_d_pinRow(p))

DRDecide ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: detailRefinement_d_decide(p))

DRRecover ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: detailRefinement_d_recover(p))

DRValidate ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: \E s \in {0, 1, 2}: detailRefinement_d_validate(p, s))

DRValidatePending ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: \E s \in {0, 1, 2}: detailRefinement_d_validatePending(p, s))

DRCertificate ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: \E r \in rounds: \E k \in {1, 2}: \E v \in values: detailRefinement_d_deliverCertificate(p, r, k, v))

DRVote ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: \E x \in detailRefinement_d_signed: detailRefinement_d_receiveVotes(p, <<x>>))

DRRow ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: \E q \in correct: \E k \in {1, 2}: detailRefinement_d_receiveVotes(p, detailRefinement_d_toList(detailRefinement_d_rowVotes(detailRefinement_d_nodes[q], k))))

DRHeader ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: \E h \in detailRefinement_d_headers: \E a \in {FALSE, TRUE}: \E s \in {0, 1, 2}: detailRefinement_d_deliverHeader(p, h, a, s))

DRDecision ==
  /\ capture
  /\ didStep' := TRUE
  /\ (\E p \in correct: \E h \in detailRefinement_d_headers: \E s \in {0, 1, 2}: detailRefinement_d_receiveDecision(p, h, s))

DRStutter ==
  /\ capture
  /\ didStep' := TRUE
  /\ (detailRefinement_d_stutter)

DRFrame ==
  /\ capture
  /\ didStep' := TRUE
  /\ (detailRefinement_d_arbitraryFrame)

DRProjectionPost == (IF didStep THEN (projection) ELSE TRUE) = TRUE

DRDecisionsPost == (IF didStep THEN (decisions) ELSE TRUE) = TRUE

DRTypingPost == (IF didStep THEN (typedAt(detailRefinement_d_nodes, detailRefinement_d_signed, detailRefinement_d_headers)) ELSE TRUE) = TRUE

DRStructurePost == (IF didStep THEN (structuralAt(detailRefinement_d_nodes, detailRefinement_d_signed, detailRefinement_d_headers)) ELSE TRUE) = TRUE

DRFullPost == (IF didStep THEN (proof) ELSE TRUE) = TRUE

DRNeverStep == didStep = FALSE

DRAll == DRPublish \/ DRPVReady \/ DRPVTimeout \/ DRPolka \/ DRNilPC \/ DRTimeoutRound \/ DRPinRow \/ DRDecide \/ DRRecover \/ DRValidate \/ DRValidatePending \/ DRCertificate \/ DRVote \/ DRRow \/ DRHeader \/ DRDecision \/ DRStutter \/ DRFrame

\* Exact branch-disjunction groups, not added guards.
DRLocal == DRPublish \/ DRTimeoutRound \/ DRPinRow \/ DRDecide \/ DRRecover \/ DRValidate \/ DRValidatePending \/ DRStutter
DRVoting == DRPVReady \/ DRPVTimeout \/ DRPolka \/ DRNilPC
DRDelivery == DRCertificate \/ DRVote \/ DRRow \/ DRHeader \/ DRDecision \/ DRFrame
================================================================================
