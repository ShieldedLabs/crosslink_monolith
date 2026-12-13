--------------------------- MODULE detailRefinement ---------------------------

EXTENDS Integers, Sequences, FiniteSets, TLC, Apalache, Variants

(*
  @type: (() => Set(Int));
*)
members == { 0, 1, 2, 3 }

(*
  @type: (() => Set(Int));
*)
correct == { 0, 1 }

(*
  @type: (() => Set(Int));
*)
rounds == { 0, 1 }

(*
  @type: (() => Set(Int));
*)
values == { 0, 1, 2 }

(*
  @type: (() => Set(Int));
*)
rowValues == { (-1), 0, 1, 2 }

(*
  @type: (() => Set(Int));
*)
roundOrAbsent == { (-1), 0, 1 }

VARIABLE
  (*
    @type: { lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) };
  *)
  beforeKernel

(*
  @type: (() => (Int -> Int));
*)
detailRefinement_d_WEIGHTS ==
  SetAsFun({ <<0, 3>>, <<1, 3>>, <<2, 1>>, <<3, 1>> })

(*
  @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int, Int, Int) => Bool);
*)
hasVote(ss_136, p_136, r_136, k_136) ==
  \E v_134 \in ss_136:
    (v_134["signer"] = p_136 /\ v_134["round"] = r_136) /\ v_134["kind"] = k_136

(*
  @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int, Int, Int) => Set(Int));
*)
detailRefinement_d_tupleSigners(detailRefinement_d_vs_2299, detailRefinement_d_r_2299,
detailRefinement_d_k_2299, detailRefinement_d_v_2299) ==
  {
    (detailRefinement_d_x_2297["signer"]):
      detailRefinement_d_x_2297 \in
        {
          detailRefinement_d_x_2291 \in detailRefinement_d_vs_2299:
            (detailRefinement_d_x_2291["round"] = detailRefinement_d_r_2299
                /\ detailRefinement_d_x_2291["kind"] = detailRefinement_d_k_2299)
              /\ detailRefinement_d_x_2291["value"] = detailRefinement_d_v_2299
        }
  }

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_VALUES == { 1, 2 }

(*
  @type: (() => Int);
*)
detailRefinement_d_nil == 0

(*
  @type: ((Int, Int, Int, Int) => { kind: Int, round: Int, signer: Int, value: Int });
*)
detailRefinement_d_vote(detailRefinement_d_p_2162, detailRefinement_d_r_2162, detailRefinement_d_k_2162,
detailRefinement_d_v_2162) ==
  [signer |-> detailRefinement_d_p_2162,
    round |-> detailRefinement_d_r_2162,
    kind |-> detailRefinement_d_k_2162,
    value |-> detailRefinement_d_v_2162]

(*
  @type: (() => Int);
*)
detailRefinement_d_prevote == 1

(*
  @type: (() => Int);
*)
detailRefinement_d_precommit == 2

(*
  @type: ((Int, Int, Int) => { round: Int, salt: Int, value: Int, vr: Int });
*)
detailRefinement_d_header(detailRefinement_d_r_2180, detailRefinement_d_v_2180, detailRefinement_d_vr_2180) ==
  [round |-> detailRefinement_d_r_2180,
    value |-> detailRefinement_d_v_2180,
    vr |-> detailRefinement_d_vr_2180,
    salt |-> 0]

(*
  @type: (() => Int);
*)
detailRefinement_d_absent == -1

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
  @type: (() => Set(Int));
*)
detailRefinement_d_FAULTY == { 2, 3 }

(*
  @type: (() => Int);
*)
detailRefinement_d_MAX_ROUND == 1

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
  @type: (() => Int);
*)
detailRefinement_d_propose == 0

(*
  @type: ((Seq({ kind: Int, round: Int, signer: Int, value: Int })) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_toSet(detailRefinement_d_xs_2090) ==
  (LET (*
    @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), { kind: Int, round: Int, signer: Int, value: Int }) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA11(detailRefinement_d_ss_2088, detailRefinement_d_v_2088) ==
    detailRefinement_d_ss_2088 \union {detailRefinement_d_v_2088}
  IN
  ApaFoldSeqLeft(__QUINT_LAMBDA11, {}, detailRefinement_d_xs_2090))

(*
  @type: (({ kind: Int, round: Int, signer: Int, value: Int }, { kind: Int, round: Int, signer: Int, value: Int }) => Bool);
*)
detailRefinement_d_better(detailRefinement_d_a_2625, detailRefinement_d_b_2625) ==
  detailRefinement_d_a_2625["round"] > detailRefinement_d_b_2625["round"]
    \/ (detailRefinement_d_a_2625["round"] = detailRefinement_d_b_2625["round"]
      /\ (detailRefinement_d_a_2625["kind"] > detailRefinement_d_b_2625["kind"]
        \/ (detailRefinement_d_a_2625["kind"]
            = detailRefinement_d_b_2625["kind"]
          /\ detailRefinement_d_a_2625["value"]
            < detailRefinement_d_b_2625["value"])))

(*
  @type: (() => Int);
*)
detailRefinement_d_decided == 3

(*
  @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int })) => Seq({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_toList(detailRefinement_d_ss_2106) ==
  (LET (*
    @type: ((Seq({ kind: Int, round: Int, signer: Int, value: Int }), { kind: Int, round: Int, signer: Int, value: Int }) => Seq({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA14(detailRefinement_d_xs_2104, detailRefinement_d_v_2104) ==
    Append(detailRefinement_d_xs_2104, detailRefinement_d_v_2104)
  IN
  ApaFoldSet(__QUINT_LAMBDA14, <<>>, detailRefinement_d_ss_2106))

(*
  @type: ((Set(<<Int, Int, Int>>), Int, Int) => Bool);
*)
kernelVoted(vs_1218, p_1218, r_1218) ==
  \E v_1216 \in values: <<p_1218, r_1218, v_1216>> \in vs_1218

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int })) => { lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) });
*)
project(ns_1173, ss_1173) ==
  [pv |->
      {
        (<<v_1116["signer"], v_1116["round"], v_1116["value"]>>):
          v_1116 \in { v_1103 \in ss_1173: v_1103["kind"] = 1 }
      },
    pc |->
      {
        (<<v_1139["signer"], v_1139["round"], v_1139["value"]>>):
          v_1139 \in { v_1126 \in ss_1173: v_1126["kind"] = 2 }
      },
    round |-> [ p_1149 \in correct |-> ns_1173[p_1149]["round"] ],
    lockRound |-> [ p_1159 \in correct |-> ns_1173[p_1159]["lockRound"] ],
    lockId |-> [ p_1169 \in correct |-> ns_1173[p_1169]["lockValue"] ]]

(*
  @type: ((Set(Int)) => Int);
*)
detailRefinement_d_weight(detailRefinement_d_ss_1972) ==
  (LET (*
    @type: ((Int, Int) => Int);
  *)
  __QUINT_LAMBDA0(detailRefinement_d_w_1970, detailRefinement_d_p_1970) ==
    detailRefinement_d_w_1970
      + (detailRefinement_d_WEIGHTS)[detailRefinement_d_p_1970]
  IN
  ApaFoldSet(__QUINT_LAMBDA0, 0, detailRefinement_d_ss_1972))

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_members == DOMAIN detailRefinement_d_WEIGHTS

(*
  @type: ((Int, Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_byzantineVotes(detailRefinement_d_p_2432, detailRefinement_d_r_2432) ==
  (LET (*
    @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA1(detailRefinement_d_vs_2430, detailRefinement_d_v_2430) ==
    detailRefinement_d_vs_2430
      \union { (detailRefinement_d_vote(detailRefinement_d_p_2432, detailRefinement_d_r_2432,
        (detailRefinement_d_prevote), detailRefinement_d_v_2430)),
        (detailRefinement_d_vote(detailRefinement_d_p_2432, detailRefinement_d_r_2432,
        (detailRefinement_d_precommit), detailRefinement_d_v_2430)) }
  IN
  ApaFoldSet(__QUINT_LAMBDA1, {(detailRefinement_d_vote(detailRefinement_d_p_2432,
  detailRefinement_d_r_2432, 0, (detailRefinement_d_nil)))}, (detailRefinement_d_VALUES
    \union {(detailRefinement_d_nil)})))

(*
  @type: ((Int, Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
*)
detailRefinement_d_byzantineHeaders(detailRefinement_d_r_2465, detailRefinement_d_v_2465) ==
  (LET (*
    @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
  *)
  __QUINT_LAMBDA4(detailRefinement_d_hs_2463, detailRefinement_d_vr_2463) ==
    detailRefinement_d_hs_2463
      \union { (detailRefinement_d_header(detailRefinement_d_r_2465, detailRefinement_d_v_2465,
        detailRefinement_d_vr_2463)),
        [
          (detailRefinement_d_header(detailRefinement_d_r_2465, detailRefinement_d_v_2465,
          detailRefinement_d_vr_2463)) EXCEPT
            !["salt"] = 1
        ] }
  IN
  ApaFoldSet(__QUINT_LAMBDA4, {}, (-1 .. detailRefinement_d_r_2465 - 1)))

(*
  @type: (() => { round: Int, salt: Int, value: Int, vr: Int });
*)
detailRefinement_d_noHeader ==
  detailRefinement_d_header(0, (detailRefinement_d_nil), (detailRefinement_d_absent))

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_rounds == 0 .. detailRefinement_d_MAX_ROUND

(*
  @type: (() => Bool);
*)
detailRefinement_d_stutter ==
  detailRefinement_d_nodes' := detailRefinement_d_nodes
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int, { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_selected(detailRefinement_d_p_2676, detailRefinement_d_n_2676,
detailRefinement_d_packet_2676) ==
  LET (*
    @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  detailRefinement_d_future ==
    {
      detailRefinement_d_v_2652 \in
        detailRefinement_d_toSet(detailRefinement_d_packet_2676):
        detailRefinement_d_v_2652["signer"] /= detailRefinement_d_p_2676
          /\ detailRefinement_d_v_2652["round"]
            > detailRefinement_d_n_2676["round"]
    }
  IN
  {
    detailRefinement_d_v_2673 \in detailRefinement_d_future:
      ~(\E detailRefinement_d_w_2670 \in detailRefinement_d_future:
        detailRefinement_d_w_2670["signer"]
            = detailRefinement_d_v_2673["signer"]
          /\ detailRefinement_d_better(detailRefinement_d_w_2670, detailRefinement_d_v_2673))
  }

(*
  @type: ((Int, Int) => Bool);
*)
detailRefinement_d_verdictOK(detailRefinement_d_v_2259, detailRefinement_d_status_2259) ==
  (detailRefinement_d_status_2259 = 0
      \/ (detailRefinement_d_status_2259 = 1
        /\ detailRefinement_d_v_2259 \in detailRefinement_d_VALID))
    \/ (detailRefinement_d_status_2259 = 2
      /\ ~(detailRefinement_d_v_2259 \in detailRefinement_d_VALID))

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }) => Bool);
*)
detailRefinement_d_permits(detailRefinement_d_n_3446) ==
  (detailRefinement_d_n_3446["lockRound"] = detailRefinement_d_absent
      \/ detailRefinement_d_n_3446["lockValue"]
        = detailRefinement_d_n_3446["slot"]["value"])
    \/ ((detailRefinement_d_n_3446["slot"]["vr"] >= 0
        /\ detailRefinement_d_n_3446["justified"])
      /\ detailRefinement_d_n_3446["lockRound"]
        <= detailRefinement_d_n_3446["slot"]["vr"])

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_nilPC(detailRefinement_d_p_3751) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3751]
  IN
  (detailRefinement_d_n)["phase"] = detailRefinement_d_prevote
    /\ (detailRefinement_d_n)["ownPC"] = detailRefinement_d_absent
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3751] =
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
                      ![detailRefinement_d_p_3751] = detailRefinement_d_nil
                  ]
            ]
      ]
    /\ detailRefinement_d_signed'
      := detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3751, (detailRefinement_d_n)[
          "round"
        ], (detailRefinement_d_precommit), (detailRefinement_d_nil)))}
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_decide(detailRefinement_d_p_4133) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_4133]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ (detailRefinement_d_n)["hasPending"]
    /\ (detailRefinement_d_n)["pendingStatus"] = 1
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_4133] =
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
  @type: (() => Int);
*)
detailRefinement_d_total ==
  detailRefinement_d_weight((detailRefinement_d_members))

(*
  @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
voteUniverse ==
  (LET (*
    @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA3(vs_77, p_77) ==
    (LET (*
      @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
    *)
    __QUINT_LAMBDA2(rs_75, r_75) ==
      rs_75 \union detailRefinement_d_byzantineVotes(p_77, r_75)
    IN
    ApaFoldSet(__QUINT_LAMBDA2, vs_77, (rounds)))
  IN
  ApaFoldSet(__QUINT_LAMBDA3, {}, (members)))

(*
  @type: (() => Set({ round: Int, salt: Int, value: Int, vr: Int }));
*)
headerUniverse ==
  (LET (*
    @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
  *)
  __QUINT_LAMBDA6(hs_97, r_97) ==
    (LET (*
      @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
    *)
    __QUINT_LAMBDA5(vs_95, v_95) ==
      vs_95 \union detailRefinement_d_byzantineHeaders(r_97, v_95)
    IN
    ApaFoldSet(__QUINT_LAMBDA5, hs_97, { 1, 2 }))
  IN
  ApaFoldSet(__QUINT_LAMBDA6, {}, (rounds)))

(*
  @type: (() => Bool);
*)
initialProjection ==
  project(detailRefinement_d_nodes, detailRefinement_d_signed)
    = [pv |-> { 2, 3 } \X rounds \X values,
      pc |-> { 2, 3 } \X rounds \X values,
      round |-> [ id__1496 \in correct |-> 0 ],
      lockRound |-> [ id__1503 \in correct |-> -1 ],
      lockId |-> [ id__1509 \in correct |-> 0 ]]

(*
  @type: (((Int -> Int)) => Set(Int));
*)
detailRefinement_d_rowOccupied(detailRefinement_d_row_2363) ==
  {
    detailRefinement_d_p_2361 \in detailRefinement_d_members:
      detailRefinement_d_row_2363[detailRefinement_d_p_2361]
        /= detailRefinement_d_absent
  }

(*
  @type: (() => Bool);
*)
capture ==
  beforeKernel' := project(detailRefinement_d_nodes, detailRefinement_d_signed)

(*
  @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_allFaultyVotes ==
  (LET (*
    @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  __QUINT_LAMBDA8(detailRefinement_d_vs_2482, detailRefinement_d_p_2482) ==
    (LET (*
      @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
    *)
    __QUINT_LAMBDA7(detailRefinement_d_rs_2480, detailRefinement_d_r_2480) ==
      detailRefinement_d_rs_2480
        \union detailRefinement_d_byzantineVotes(detailRefinement_d_p_2482, detailRefinement_d_r_2480)
    IN
    ApaFoldSet(__QUINT_LAMBDA7, detailRefinement_d_vs_2482, (detailRefinement_d_rounds)))
  IN
  ApaFoldSet(__QUINT_LAMBDA8, {}, (detailRefinement_d_FAULTY)))

(*
  @type: (() => Set(Int));
*)
detailRefinement_d_correct ==
  detailRefinement_d_members \ detailRefinement_d_FAULTY

(*
  @type: ((Int) => Int);
*)
detailRefinement_d_leader(detailRefinement_d_r_2010) ==
  detailRefinement_d_r_2010 % Cardinality((detailRefinement_d_members))

(*
  @type: (() => (Int -> Int));
*)
detailRefinement_d_emptyRow ==
  [
    detailRefinement_d___2190 \in detailRefinement_d_members |->
      detailRefinement_d_absent
  ]

(*
  @type: (((Int -> Int), Int) => Set(Int));
*)
detailRefinement_d_rowSigners(detailRefinement_d_row_2333, detailRefinement_d_v_2333) ==
  {
    detailRefinement_d_p_2331 \in detailRefinement_d_members:
      detailRefinement_d_row_2333[detailRefinement_d_p_2331]
        = detailRefinement_d_v_2333
  }

(*
  @type: ((Int, Bool) => Bool);
*)
detailRefinement_d_castPV(detailRefinement_d_p_3556, detailRefinement_d_timeout_3556) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3556]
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
    IF (~detailRefinement_d_timeout_3556 /\ (detailRefinement_d_n)["status"] = 1)
      /\ detailRefinement_d_permits((detailRefinement_d_n))
    THEN (detailRefinement_d_n)["slot"]["value"]
    ELSE detailRefinement_d_nil
  IN
  (detailRefinement_d_n)["phase"] = detailRefinement_d_propose
    /\ (detailRefinement_d_n)["ownPV"] = detailRefinement_d_absent
    /\ (detailRefinement_d_timeout_3556 \/ detailRefinement_d_ready)
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3556] =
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
                      ![detailRefinement_d_p_3556] = detailRefinement_d_v
                  ]
            ]
      ]
    /\ detailRefinement_d_signed'
      := detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3556, (detailRefinement_d_n)[
          "round"
        ], (detailRefinement_d_prevote), (detailRefinement_d_v)))}
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int, Int) => Bool);
*)
detailRefinement_d_validatePending(detailRefinement_d_p_4089, detailRefinement_d_status_4089) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_4089]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ (detailRefinement_d_n)["hasPending"]
    /\ (detailRefinement_d_n)["pendingStatus"] = 0
    /\ detailRefinement_d_verdictOK((detailRefinement_d_n)["pending"]["value"], detailRefinement_d_status_4089)
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_4089] =
            [
              [
                (detailRefinement_d_n) EXCEPT
                  !["pendingStatus"] = detailRefinement_d_status_4089
              ] EXCEPT
                !["status"] =
                  IF (detailRefinement_d_status_4089 = 1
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
  @type: ((Int, Int) => Bool);
*)
detailRefinement_d_validate(detailRefinement_d_p_4018, detailRefinement_d_status_4018) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_4018]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ (detailRefinement_d_n)["hasSlot"]
    /\ (detailRefinement_d_n)["status"] = 0
    /\ detailRefinement_d_verdictOK((detailRefinement_d_n)["slot"]["value"], detailRefinement_d_status_4018)
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_4018] =
            [
              [
                (detailRefinement_d_n) EXCEPT
                  !["status"] = detailRefinement_d_status_4018
              ] EXCEPT
                !["pendingStatus"] =
                  IF (detailRefinement_d_status_4018 = 1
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
  @type: ((Set(Int)) => Bool);
*)
detailRefinement_d_quorum(detailRefinement_d_ss_1989) ==
  3 * detailRefinement_d_weight(detailRefinement_d_ss_1989)
    > 2 * detailRefinement_d_total

(*
  @type: (() => Set({ round: Int, salt: Int, value: Int, vr: Int }));
*)
slotUniverse == headerUniverse \union {(detailRefinement_d_noHeader)}

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Int) => Set({ kind: Int, round: Int, signer: Int, value: Int }));
*)
detailRefinement_d_rowVotes(detailRefinement_d_n_2397, detailRefinement_d_k_2397) ==
  LET (*
    @type: (() => (Int -> Int));
  *)
  detailRefinement_d_row ==
    IF detailRefinement_d_k_2397 = detailRefinement_d_prevote
    THEN detailRefinement_d_n_2397["pv"]
    ELSE detailRefinement_d_n_2397["pc"]
  IN
  {
    (detailRefinement_d_vote(detailRefinement_d_p_2394, detailRefinement_d_n_2397[
      "round"
    ], detailRefinement_d_k_2397, (detailRefinement_d_row)[
      detailRefinement_d_p_2394
    ])):
      detailRefinement_d_p_2394 \in
        detailRefinement_d_rowOccupied((detailRefinement_d_row))
  }

(*
  @type: (() => Bool);
*)
detailRefinement_d_parameterAssumptions ==
  ((((((Cardinality((detailRefinement_d_members)) > 0
                /\ detailRefinement_d_members
                  = 0 .. Cardinality((detailRefinement_d_members)) - 1)
              /\ (\A detailRefinement_d_p_2032 \in detailRefinement_d_members:
                (detailRefinement_d_WEIGHTS)[detailRefinement_d_p_2032] > 0))
            /\ detailRefinement_d_FAULTY \subseteq detailRefinement_d_members)
          /\ 3 * detailRefinement_d_weight((detailRefinement_d_FAULTY))
            < detailRefinement_d_total)
        /\ detailRefinement_d_MAX_ROUND >= 0)
      /\ detailRefinement_d_VALID \subseteq detailRefinement_d_VALUES)
    /\ (\A detailRefinement_d_v_2059 \in detailRefinement_d_VALUES:
      detailRefinement_d_v_2059 > 0)

(*
  @type: (() => Set({ round: Int, salt: Int, value: Int, vr: Int }));
*)
detailRefinement_d_allFaultyHeaders ==
  (LET (*
    @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
  *)
  __QUINT_LAMBDA10(detailRefinement_d_hs_2507, detailRefinement_d_r_2507) ==
    (LET (*
      @type: ((Set({ round: Int, salt: Int, value: Int, vr: Int }), Int) => Set({ round: Int, salt: Int, value: Int, vr: Int }));
    *)
    __QUINT_LAMBDA9(detailRefinement_d_vs_2505, detailRefinement_d_v_2505) ==
      detailRefinement_d_vs_2505
        \union detailRefinement_d_byzantineHeaders(detailRefinement_d_r_2507, detailRefinement_d_v_2505)
    IN
    ApaFoldSet(__QUINT_LAMBDA9, detailRefinement_d_hs_2507, (detailRefinement_d_VALUES)))
  IN
  ApaFoldSet(__QUINT_LAMBDA10, {}, {
    detailRefinement_d_r_2491 \in detailRefinement_d_rounds:
      detailRefinement_d_leader(detailRefinement_d_r_2491)
        \in detailRefinement_d_FAULTY
  }))

(*
  @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_initialNode ==
  [round |-> 0,
    phase |-> detailRefinement_d_propose,
    lockRound |-> detailRefinement_d_absent,
    lockValue |-> detailRefinement_d_nil,
    validRound |-> detailRefinement_d_absent,
    validValue |-> detailRefinement_d_nil,
    slot |-> detailRefinement_d_noHeader,
    hasSlot |-> FALSE,
    justified |-> FALSE,
    status |-> 0,
    pending |-> detailRefinement_d_noHeader,
    hasPending |-> FALSE,
    pendingStatus |-> 0,
    decision |-> detailRefinement_d_nil,
    ownPV |-> detailRefinement_d_absent,
    ownPC |-> detailRefinement_d_absent,
    pv |-> detailRefinement_d_emptyRow,
    pc |-> detailRefinement_d_emptyRow,
    entry |-> {}]

(*
  @type: ((Bool) => Bool);
*)
check(ok_1535) == capture /\ ok_1535 /\ detailRefinement_d_stutter

(*
  @type: ((Set(Int)) => Bool);
*)
detailRefinement_d_witness(detailRefinement_d_ss_2001) ==
  3 * detailRefinement_d_weight(detailRefinement_d_ss_2001)
    > detailRefinement_d_total

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Int, Set({ kind: Int, round: Int, signer: Int, value: Int })) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_enter(detailRefinement_d_n_2579, detailRefinement_d_r_2579, detailRefinement_d_entry_2579) ==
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
                        detailRefinement_d_n_2579 EXCEPT
                          !["round"] = detailRefinement_d_r_2579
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
      !["entry"] = detailRefinement_d_entry_2579
  ]

(*
  @type: ((Int, Bool) => Bool);
*)
pv(p_1566, timeout_1566) ==
  capture /\ detailRefinement_d_castPV(p_1566, timeout_1566)

(*
  @type: ((Int) => Bool);
*)
nilPC(p_1580) == capture /\ detailRefinement_d_nilPC(p_1580)

(*
  @type: ((Int, Int) => Bool);
*)
validatePending(p_1620, status_1620) ==
  capture /\ detailRefinement_d_validatePending(p_1620, status_1620)

(*
  @type: ((Int) => Bool);
*)
decide(p_1627) == capture /\ detailRefinement_d_decide(p_1627)

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_recover(detailRefinement_d_p_4170) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_4170]
  IN
  detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_4170] =
            [
              [
                (detailRefinement_d_n) EXCEPT
                  !["pv"] =
                    [
                      (detailRefinement_d_emptyRow) EXCEPT
                        ![detailRefinement_d_p_4170] =
                          (detailRefinement_d_n)["ownPV"]
                    ]
              ] EXCEPT
                !["pc"] =
                  [
                    (detailRefinement_d_emptyRow) EXCEPT
                      ![detailRefinement_d_p_4170] =
                        (detailRefinement_d_n)["ownPC"]
                  ]
            ]
      ]
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: (() => Bool);
*)
idle == capture /\ detailRefinement_d_stutter

(*
  @type: (({ lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) }, Int, Int) => Bool);
*)
kernelPolka(a_1195, r_1195, v_1195) ==
  detailRefinement_d_quorum({
    p_1192 \in members:
      <<p_1192, r_1195, v_1195>> \in a_1195["pv"]
  })

(*
  @type: ((Set({ kind: Int, round: Int, signer: Int, value: Int }), Int, Int, Int) => Bool);
*)
cert(ss_154, r_154, k_154, v_154) ==
  detailRefinement_d_quorum((detailRefinement_d_tupleSigners(ss_154, r_154, k_154,
  v_154)))

(*
  @type: (() => Bool);
*)
detailRefinement_d_init ==
  detailRefinement_d_parameterAssumptions
    /\ detailRefinement_d_signed'
      := detailRefinement_d_allFaultyVotes
        \union {
          (detailRefinement_d_vote(detailRefinement_d_p_2520, 0, 0, (detailRefinement_d_nil))):
            detailRefinement_d_p_2520 \in detailRefinement_d_correct
        }
    /\ detailRefinement_d_headers' := detailRefinement_d_allFaultyHeaders
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d___2531 \in detailRefinement_d_correct |->
          detailRefinement_d_initialNode
      ]

(*
  @type: ((Int, Int, Int) => Bool);
*)
detailRefinement_d_certificate(detailRefinement_d_r_2314, detailRefinement_d_k_2314,
detailRefinement_d_v_2314) ==
  detailRefinement_d_quorum((detailRefinement_d_tupleSigners(detailRefinement_d_signed,
  detailRefinement_d_r_2314, detailRefinement_d_k_2314, detailRefinement_d_v_2314)))

(*
  @type: ((Int, { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => Int);
*)
detailRefinement_d_jumpRound(detailRefinement_d_p_2731, detailRefinement_d_n_2731,
detailRefinement_d_packet_2731) ==
  LET (*
    @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  detailRefinement_d_choices ==
    detailRefinement_d_selected(detailRefinement_d_p_2731, detailRefinement_d_n_2731,
    detailRefinement_d_packet_2731)
  IN
  (LET (*
    @type: ((Int, Int) => Int);
  *)
  __QUINT_LAMBDA12(detailRefinement_d_a_2728, detailRefinement_d_b_2728) ==
    IF detailRefinement_d_a_2728 > detailRefinement_d_b_2728
    THEN detailRefinement_d_a_2728
    ELSE detailRefinement_d_b_2728
  IN
  ApaFoldSet(__QUINT_LAMBDA12, detailRefinement_d_n_2731["round"], {
    detailRefinement_d_r_2715 \in detailRefinement_d_rounds:
      detailRefinement_d_r_2715 > detailRefinement_d_n_2731["round"]
        /\ detailRefinement_d_witness({
          (detailRefinement_d_v_2711["signer"]):
            detailRefinement_d_v_2711 \in
              {
                detailRefinement_d_v_2705 \in detailRefinement_d_choices:
                  detailRefinement_d_v_2705["round"]
                    >= detailRefinement_d_r_2715
              }
        })
  }))

(*
  @type: ((Int, { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, { kind: Int, round: Int, signer: Int, value: Int }, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_mergeVote(detailRefinement_d_p_2864, detailRefinement_d_n_2864,
detailRefinement_d_v_2864, detailRefinement_d_packet_2864) ==
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_own ==
    IF detailRefinement_d_v_2864["kind"] = detailRefinement_d_prevote
    THEN detailRefinement_d_n_2864["ownPV"]
    ELSE detailRefinement_d_n_2864["ownPC"]
  IN
  LET (*
    @type: (() => (Int -> Int));
  *)
  detailRefinement_d_row ==
    IF detailRefinement_d_v_2864["kind"] = detailRefinement_d_prevote
    THEN detailRefinement_d_n_2864["pv"]
    ELSE detailRefinement_d_n_2864["pc"]
  IN
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_old ==
    (detailRefinement_d_row)[detailRefinement_d_v_2864["signer"]]
  IN
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_supported ==
    detailRefinement_d_quorum((detailRefinement_d_tupleSigners((detailRefinement_d_toSet(detailRefinement_d_packet_2864)),
    detailRefinement_d_v_2864["round"], detailRefinement_d_v_2864["kind"], detailRefinement_d_v_2864[
      "value"
    ])))
  IN
  IF (detailRefinement_d_v_2864["round"] /= detailRefinement_d_n_2864["round"]
      \/ detailRefinement_d_v_2864["kind"] = 0)
    \/ (detailRefinement_d_v_2864["signer"] = detailRefinement_d_p_2864
      /\ detailRefinement_d_own /= detailRefinement_d_absent)
  THEN detailRefinement_d_n_2864
  ELSE IF (detailRefinement_d_old /= detailRefinement_d_absent
      /\ detailRefinement_d_old /= detailRefinement_d_v_2864["value"])
    /\ ~detailRefinement_d_supported
  THEN detailRefinement_d_n_2864
  ELSE IF detailRefinement_d_v_2864["kind"] = detailRefinement_d_prevote
  THEN [
    detailRefinement_d_n_2864 EXCEPT
      !["pv"] =
        [
          detailRefinement_d_n_2864["pv"] EXCEPT
            ![detailRefinement_d_v_2864["signer"]] =
              detailRefinement_d_v_2864["value"]
        ]
  ]
  ELSE [
    detailRefinement_d_n_2864 EXCEPT
      !["pc"] =
        [
          detailRefinement_d_n_2864["pc"] EXCEPT
            ![detailRefinement_d_v_2864["signer"]] =
              detailRefinement_d_v_2864["value"]
        ]
  ]

(*
  @type: (((Int -> Int), Int) => Bool);
*)
detailRefinement_d_rowQuorum(detailRefinement_d_row_2346, detailRefinement_d_v_2346) ==
  detailRefinement_d_quorum((detailRefinement_d_rowSigners(detailRefinement_d_row_2346,
  detailRefinement_d_v_2346)))

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_timeoutRound(detailRefinement_d_p_3807) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3807]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ (detailRefinement_d_n)["round"] < detailRefinement_d_MAX_ROUND
    /\ detailRefinement_d_quorum((detailRefinement_d_rowOccupied((detailRefinement_d_n)[
      "pc"
    ])))
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3807] =
            detailRefinement_d_enter((detailRefinement_d_n), ((detailRefinement_d_n)[
              "round"
            ]
              + 1), (detailRefinement_d_rowVotes((detailRefinement_d_n), (detailRefinement_d_precommit))))
      ]
    /\ detailRefinement_d_signed'
      := detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3807, ((detailRefinement_d_n)[
          "round"
        ]
          + 1), 0, (detailRefinement_d_nil)))}
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int) => Bool);
*)
recover(p_1634) == capture /\ detailRefinement_d_recover(p_1634)

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int }), Set({ round: Int, salt: Int, value: Int, vr: Int })) => Bool);
*)
typedAt(ns_305, ss_305, hs_305) ==
  DOMAIN ns_305 = correct
    /\ ss_305 \subseteq voteUniverse
    /\ hs_305 \subseteq headerUniverse
    /\ detailRefinement_d_allFaultyVotes \subseteq ss_305
    /\ detailRefinement_d_allFaultyHeaders \subseteq hs_305
    /\ (\A p_302 \in correct:
      LET (*
        @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
      *)
      n == ns_305[p_302]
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
        /\ (\A q_293 \in members:
          (n)["pv"][q_293] \in rowValues /\ (n)["pc"][q_293] \in rowValues)
        /\ (n)["entry"] \subseteq voteUniverse)

(*
  @type: (({ lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) }, { lockId: (Int -> Int), lockRound: (Int -> Int), pc: Set(<<Int, Int, Int>>), pv: Set(<<Int, Int, Int>>), round: (Int -> Int) }) => Bool);
*)
kernelNext(a_1415, b_1415) ==
  b_1415 = a_1415
    \/ (\E p_1253 \in correct:
      \E r_1251 \in rounds:
        r_1251 > a_1415["round"][p_1253]
          /\ b_1415
            = [
              a_1415 EXCEPT
                !["round"] = [ a_1415["round"] EXCEPT ![p_1253] = r_1251 ]
            ])
    \/ (\E p_1331 \in correct:
      \E v_1329 \in values:
        LET (*@type: (() => Int); *) r == a_1415["round"][p_1331] IN
        ~(kernelVoted(a_1415["pv"], p_1331, (r)))
          /\ (((v_1329 = 0 \/ a_1415["lockRound"][p_1331] = -1)
              \/ a_1415["lockId"][p_1331] = v_1329)
            \/ (\E vr_1310 \in rounds:
              (vr_1310 < r /\ a_1415["lockRound"][p_1331] <= vr_1310)
                /\ kernelPolka(a_1415, vr_1310, v_1329)))
          /\ b_1415
            = [
              a_1415 EXCEPT
                !["pv"] = a_1415["pv"] \union {<<p_1331, (r), v_1329>>}
            ])
    \/ (\E p_1412 \in correct:
      \E v_1410 \in values:
        LET (*@type: (() => Int); *) r == a_1415["round"][p_1412] IN
        kernelVoted(a_1415["pv"], p_1412, (r))
          /\ ~(kernelVoted(a_1415["pc"], p_1412, (r)))
          /\ (v_1410 = 0 \/ kernelPolka(a_1415, (r), v_1410))
          /\ b_1415
            = [
              [
                [
                  a_1415 EXCEPT
                    !["pc"] = a_1415["pc"] \union {<<p_1412, (r), v_1410>>}
                ] EXCEPT
                  !["lockRound"] =
                    IF v_1410 = 0
                    THEN a_1415["lockRound"]
                    ELSE [ a_1415["lockRound"] EXCEPT ![p_1412] = r ]
              ] EXCEPT
                !["lockId"] =
                  IF v_1410 = 0
                  THEN a_1415["lockId"]
                  ELSE [ a_1415["lockId"] EXCEPT ![p_1412] = v_1410 ]
            ])

(*
  @type: (() => Bool);
*)
decisions ==
  \A p_1467 \in correct:
    LET (*
      @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
    *)
    n == detailRefinement_d_nodes[p_1467]
    IN
    (n)["decision"] /= 0
      => (((n)["hasPending"] /\ (n)["pendingStatus"] = 1)
          /\ (n)["decision"] = (n)["pending"]["value"])
        /\ cert(detailRefinement_d_signed, (n)["pending"]["round"], 2, (n)[
          "decision"
        ])

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int }), Set({ round: Int, salt: Int, value: Int, vr: Int })) => Bool);
*)
structuralAt(ns_719, ss_719, hs_719) ==
  (\A p_360 \in correct:
      \A r_358 \in rounds:
        \A k_356 \in { 1, 2 }:
          Cardinality({
            (v_351["value"]):
              v_351 \in
                {
                  v_345 \in ss_719:
                    (v_345["signer"] = p_360 /\ v_345["round"] = r_358)
                      /\ v_345["kind"] = k_356
                }
          })
            <= 1)
    /\ (\A p_716 \in correct:
      LET (*
        @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
      *)
      n == ns_719[p_716]
      IN
      (\A v_385 \in { v_375 \in ss_719: v_375["signer"] = p_716 }:
          v_385["round"] <= (n)["round"])
        /\ (\A v_420 \in values:
          (detailRefinement_d_vote(p_716, (n)["round"], 1, v_420) \in ss_719)
              = ((n)["ownPV"] = v_420)
            /\ (detailRefinement_d_vote(p_716, (n)["round"], 2, v_420)
              \in ss_719)
              = ((n)["ownPC"] = v_420))
        /\ ((n)["ownPC"] /= -1 => (n)["ownPV"] /= -1)
        /\ ((n)["phase"] = 0 => (n)["ownPV"] = -1 /\ (n)["ownPC"] = -1)
        /\ ((n)["phase"] = 1 => (n)["ownPV"] /= -1 /\ (n)["ownPC"] = -1)
        /\ ((n)["phase"] = 2 => (n)["ownPV"] /= -1 /\ (n)["ownPC"] /= -1)
        /\ ((n)["validRound"] = (n)["round"] => (n)["phase"] \in { 2, 3 })
        /\ detailRefinement_d_rowVotes((n), 1)
          \union detailRefinement_d_rowVotes((n), 2)
          \subseteq ss_719
        /\ (n)["lockRound"] <= (n)["validRound"]
        /\ (n)["validRound"] <= (n)["round"]
        /\ ((n)["lockRound"] = -1) = ((n)["lockValue"] = 0)
        /\ ((n)["validRound"] = -1) = ((n)["validValue"] = 0)
        /\ ((n)["validRound"] /= -1
          => cert(ss_719, (n)["validRound"], 1, (n)["validValue"]))
        /\ ((n)["lockRound"] /= -1
          => cert(ss_719, (n)["lockRound"], 1, (n)["lockValue"]))
        /\ ((n)["ownPC"] > 0
          => (n)["lockRound"] = (n)["round"] /\ (n)["lockValue"] = (n)["ownPC"])
        /\ ((n)["hasSlot"]
          => (n)["slot"]["round"] = (n)["round"] /\ (n)["slot"] \in hs_719)
        /\ ((n)["justified"]
          => ((n)["hasSlot"] /\ (n)["slot"]["vr"] >= 0)
            /\ cert(ss_719, (n)["slot"]["vr"], 1, (n)["slot"]["value"]))
        /\ ((n)["hasPending"]
          => (n)["pending"] \in hs_719
            /\ cert(ss_719, (n)["pending"]["round"], 2, (n)["pending"]["value"]))
        /\ ((n)["phase"] = 3) = ((n)["decision"] /= 0)
        /\ ((n)["decision"] /= 0
          => ((n)["hasPending"] /\ (n)["pendingStatus"] = 1)
            /\ (n)["decision"] = (n)["pending"]["value"]))

(*
  @type: (() => Bool);
*)
init ==
  detailRefinement_d_init
    /\ beforeKernel'
      := project([ id__761 \in correct |-> detailRefinement_d_initialNode ], (detailRefinement_d_allFaultyVotes
        \union { (detailRefinement_d_vote(p_771, 0, 0, 0)): p_771 \in correct }))

(*
  @type: ((Int, Int) => Bool);
*)
detailRefinement_d_publish(detailRefinement_d_p_3404, detailRefinement_d_v_3404) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3404]
  IN
  LET (*
    @type: (() => { round: Int, salt: Int, value: Int, vr: Int });
  *)
  detailRefinement_d_h ==
    IF (detailRefinement_d_n)["validRound"] = detailRefinement_d_absent
    THEN detailRefinement_d_header((detailRefinement_d_n)["round"], detailRefinement_d_v_3404,
    (detailRefinement_d_absent))
    ELSE detailRefinement_d_header((detailRefinement_d_n)["round"], (detailRefinement_d_n)[
      "validValue"
    ], (detailRefinement_d_n)["validRound"])
  IN
  (detailRefinement_d_n)["phase"] = detailRefinement_d_propose
    /\ detailRefinement_d_leader((detailRefinement_d_n)["round"])
      = detailRefinement_d_p_3404
    /\ (detailRefinement_d_n)["ownPV"] = detailRefinement_d_absent
    /\ (detailRefinement_d_h)["value"] \in detailRefinement_d_VALID
    /\ ~(\E detailRefinement_d_x_3353 \in detailRefinement_d_headers:
      detailRefinement_d_x_3353["round"] = (detailRefinement_d_n)["round"])
    /\ ((detailRefinement_d_n)["validRound"] = detailRefinement_d_absent
      \/ detailRefinement_d_certificate((detailRefinement_d_n)["validRound"], (detailRefinement_d_prevote),
      (detailRefinement_d_h)["value"]))
    /\ detailRefinement_d_headers'
      := detailRefinement_d_headers \union {(detailRefinement_d_h)}
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3404] =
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
  @type: ((Int, { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_mergePacket(detailRefinement_d_p_2915, detailRefinement_d_n_2915,
detailRefinement_d_packet_2915) ==
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_r ==
    detailRefinement_d_jumpRound(detailRefinement_d_p_2915, detailRefinement_d_n_2915,
    detailRefinement_d_packet_2915)
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_afterJump ==
    IF detailRefinement_d_r > detailRefinement_d_n_2915["round"]
    THEN detailRefinement_d_enter(detailRefinement_d_n_2915, (detailRefinement_d_r),
    {
      detailRefinement_d_v_2896 \in
        detailRefinement_d_selected(detailRefinement_d_p_2915, detailRefinement_d_n_2915,
        detailRefinement_d_packet_2915):
        detailRefinement_d_v_2896["round"] >= detailRefinement_d_r
    })
    ELSE detailRefinement_d_n_2915
  IN
  (LET (*
    @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, { kind: Int, round: Int, signer: Int, value: Int }) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  __QUINT_LAMBDA13(detailRefinement_d_state_2911, detailRefinement_d_v_2911) ==
    detailRefinement_d_mergeVote(detailRefinement_d_p_2915, detailRefinement_d_state_2911,
    detailRefinement_d_v_2911, detailRefinement_d_packet_2915)
  IN
  ApaFoldSeqLeft(__QUINT_LAMBDA13, (detailRefinement_d_afterJump), detailRefinement_d_packet_2915))

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, Int) => Bool);
*)
detailRefinement_d_supportedValue(detailRefinement_d_n_2933, detailRefinement_d_v_2933) ==
  detailRefinement_d_rowQuorum(detailRefinement_d_n_2933["pv"], detailRefinement_d_v_2933)
    \/ detailRefinement_d_rowQuorum(detailRefinement_d_n_2933["pc"], detailRefinement_d_v_2933)

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_polka(detailRefinement_d_p_3697) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3697]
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
          ![detailRefinement_d_p_3697] =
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
                      ![detailRefinement_d_p_3697] =
                        (detailRefinement_d_n)["slot"]["value"]
                  ]
                  ELSE (detailRefinement_d_n)["pc"]
            ]
      ]
    /\ detailRefinement_d_signed'
      := (IF detailRefinement_d_locks
      THEN detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3697, (detailRefinement_d_n)[
          "round"
        ], (detailRefinement_d_precommit), (detailRefinement_d_n)["slot"][
          "value"
        ]))}
      ELSE detailRefinement_d_signed)
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int) => Bool);
*)
nextRound(p_1600) == capture /\ detailRefinement_d_timeoutRound(p_1600)

(*
  @type: ((Int, { round: Int, salt: Int, value: Int, vr: Int }, Int) => Bool);
*)
detailRefinement_d_receiveDecision(detailRefinement_d_p_3947, detailRefinement_d_h_3947,
detailRefinement_d_status_3947) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3947]
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_updated ==
    IF (detailRefinement_d_n)["hasPending"]
    THEN [
      (detailRefinement_d_n) EXCEPT
        !["pendingStatus"] =
          IF detailRefinement_d_status_3947 = 1
            /\ (detailRefinement_d_n)["pending"]["value"]
              = detailRefinement_d_h_3947["value"]
          THEN 1
          ELSE (detailRefinement_d_n)["pendingStatus"]
    ]
    ELSE [
      [
        [
          (detailRefinement_d_n) EXCEPT
            !["pending"] = detailRefinement_d_h_3947
        ] EXCEPT
          !["hasPending"] = TRUE
      ] EXCEPT
        !["pendingStatus"] = detailRefinement_d_status_3947
    ]
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ detailRefinement_d_h_3947 \in detailRefinement_d_headers
    /\ detailRefinement_d_certificate(detailRefinement_d_h_3947["round"], (detailRefinement_d_precommit),
    detailRefinement_d_h_3947["value"])
    /\ detailRefinement_d_verdictOK(detailRefinement_d_h_3947["value"], detailRefinement_d_status_3947)
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3947] = detailRefinement_d_updated
      ]
    /\ detailRefinement_d_signed' := detailRefinement_d_signed
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

(*
  @type: ((Int) => Bool);
*)
detailRefinement_d_pinRow(detailRefinement_d_p_3862) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3862]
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
          ![detailRefinement_d_p_3862] =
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
  @type: (() => Bool);
*)
projection ==
  kernelNext(beforeKernel, (project(detailRefinement_d_nodes, detailRefinement_d_signed)))

(*
  @type: ((Int, Int) => Bool);
*)
publish(p_1544, v_1544) == capture /\ detailRefinement_d_publish(p_1544, v_1544)

(*
  @type: (({ decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }, { round: Int, salt: Int, value: Int, vr: Int }, Bool, Bool, Int) => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
*)
detailRefinement_d_mergeHeader(detailRefinement_d_n_3039, detailRefinement_d_h_3039,
detailRefinement_d_present_3039, detailRefinement_d_formA_3039, detailRefinement_d_status_3039) ==
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_replace ==
    (~(detailRefinement_d_n_3039["hasSlot"])
        \/ detailRefinement_d_n_3039["slot"] = detailRefinement_d_h_3039)
      \/ (detailRefinement_d_supportedValue(detailRefinement_d_n_3039, detailRefinement_d_h_3039[
          "value"
        ])
        /\ ~(detailRefinement_d_supportedValue(detailRefinement_d_n_3039, detailRefinement_d_n_3039[
          "slot"
        ][
          "value"
        ])))
  IN
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_accept ==
    (detailRefinement_d_present_3039
        /\ detailRefinement_d_h_3039["round"]
          = detailRefinement_d_n_3039["round"])
      /\ detailRefinement_d_replace
  IN
  LET (*
    @type: (() => Bool);
  *)
  detailRefinement_d_exact ==
    detailRefinement_d_n_3039["hasSlot"]
      /\ detailRefinement_d_n_3039["slot"] = detailRefinement_d_h_3039
  IN
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_oldStatus ==
    IF detailRefinement_d_exact THEN detailRefinement_d_n_3039["status"] ELSE 0
  IN
  LET (*
    @type: (() => Int);
  *)
  detailRefinement_d_resolved ==
    IF detailRefinement_d_status_3039 = 1 \/ detailRefinement_d_oldStatus = 0
    THEN detailRefinement_d_status_3039
    ELSE detailRefinement_d_oldStatus
  IN
  IF detailRefinement_d_accept
  THEN [
    [
      [
        [
          detailRefinement_d_n_3039 EXCEPT
            !["slot"] = detailRefinement_d_h_3039
        ] EXCEPT
          !["hasSlot"] = TRUE
      ] EXCEPT
        !["status"] = detailRefinement_d_resolved
    ] EXCEPT
      !["justified"] =
        (detailRefinement_d_exact /\ detailRefinement_d_n_3039["justified"])
          \/ detailRefinement_d_formA_3039
  ]
  ELSE detailRefinement_d_n_3039

(*
  @type: ((Int) => Bool);
*)
polka(p_1573) == capture /\ detailRefinement_d_polka(p_1573)

(*
  @type: ((Int, { round: Int, salt: Int, value: Int, vr: Int }, Int) => Bool);
*)
receiveDecision(p_1611, h_1611, status_1611) ==
  capture /\ detailRefinement_d_receiveDecision(p_1611, h_1611, status_1611)

(*
  @type: (((Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }), Set({ kind: Int, round: Int, signer: Int, value: Int }), Set({ round: Int, salt: Int, value: Int, vr: Int })) => Bool);
*)
invAt(ns_741, ss_741, hs_741) ==
  typedAt(ns_741, ss_741, hs_741) /\ structuralAt(ns_741, ss_741, hs_741)

(*
  @type: ((Int, Seq({ kind: Int, round: Int, signer: Int, value: Int }), { round: Int, salt: Int, value: Int, vr: Int }, Bool, Bool, Int) => Bool);
*)
detailRefinement_d_receive(detailRefinement_d_p_3186, detailRefinement_d_packet_3186,
detailRefinement_d_h_3186, detailRefinement_d_present_3186, detailRefinement_d_formA_3186,
detailRefinement_d_status_3186) ==
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_n == detailRefinement_d_nodes[detailRefinement_d_p_3186]
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_merged ==
    detailRefinement_d_mergePacket(detailRefinement_d_p_3186, (detailRefinement_d_n),
    detailRefinement_d_packet_3186)
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_bodyResolved ==
    IF ((detailRefinement_d_present_3186 /\ detailRefinement_d_status_3186 = 1)
        /\ (detailRefinement_d_merged)["hasPending"])
      /\ (detailRefinement_d_merged)["pending"]["value"]
        = detailRefinement_d_h_3186["value"]
    THEN [ (detailRefinement_d_merged) EXCEPT !["pendingStatus"] = 1 ]
    ELSE detailRefinement_d_merged
  IN
  LET (*
    @type: (() => { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int });
  *)
  detailRefinement_d_updated ==
    detailRefinement_d_mergeHeader((detailRefinement_d_bodyResolved), detailRefinement_d_h_3186,
    detailRefinement_d_present_3186, detailRefinement_d_formA_3186, detailRefinement_d_status_3186)
  IN
  (detailRefinement_d_n)["phase"] /= detailRefinement_d_decided
    /\ Len(detailRefinement_d_packet_3186)
      <= Cardinality((detailRefinement_d_members)) + 1
    /\ (\A detailRefinement_d_v_3115 \in detailRefinement_d_toSet(detailRefinement_d_packet_3186):
      detailRefinement_d_v_3115 \in detailRefinement_d_signed)
    /\ (~detailRefinement_d_present_3186
      \/ (detailRefinement_d_h_3186 \in detailRefinement_d_headers
        /\ detailRefinement_d_verdictOK(detailRefinement_d_h_3186["value"], detailRefinement_d_status_3186)))
    /\ (~detailRefinement_d_formA_3186
      \/ ((detailRefinement_d_present_3186
          /\ detailRefinement_d_h_3186["vr"] >= 0)
        /\ detailRefinement_d_quorum((detailRefinement_d_tupleSigners((detailRefinement_d_toSet(detailRefinement_d_packet_3186)),
        detailRefinement_d_h_3186["vr"], (detailRefinement_d_prevote), detailRefinement_d_h_3186[
          "value"
        ])))))
    /\ detailRefinement_d_nodes'
      := [
        detailRefinement_d_nodes EXCEPT
          ![detailRefinement_d_p_3186] = detailRefinement_d_updated
      ]
    /\ detailRefinement_d_signed'
      := (IF (detailRefinement_d_updated)["round"]
        > (detailRefinement_d_n)["round"]
      THEN detailRefinement_d_signed
        \union {(detailRefinement_d_vote(detailRefinement_d_p_3186, (detailRefinement_d_updated)[
          "round"
        ], 0, (detailRefinement_d_nil)))}
      ELSE detailRefinement_d_signed)
    /\ detailRefinement_d_headers' := detailRefinement_d_headers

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
                            \E decisions_1052 \in [(correct) -> (values)]:
                              \E ownPVs \in [(correct) -> (rowValues)]:
                                \E ownPCs \in [(correct) -> (rowValues)]:
                                  \E pvs \in [(correct \X members)
                                    -> (rowValues)]:
                                    \E pcs \in [(correct \X members)
                                      -> (rowValues)]:
                                      \E entries \in SUBSET (correct
                                        \X voteUniverse):
                                        \E ss \in SUBSET voteUniverse:
                                          \E hs \in SUBSET headerUniverse:
                                            LET (*
                                              @type: (() => (Int -> { decision: Int, entry: Set({ kind: Int, round: Int, signer: Int, value: Int }), hasPending: Bool, hasSlot: Bool, justified: Bool, lockRound: Int, lockValue: Int, ownPC: Int, ownPV: Int, pc: (Int -> Int), pending: { round: Int, salt: Int, value: Int, vr: Int }, pendingStatus: Int, phase: Int, pv: (Int -> Int), round: Int, slot: { round: Int, salt: Int, value: Int, vr: Int }, status: Int, validRound: Int, validValue: Int }));
                                            *)
                                            ns ==
                                              [
                                                p_1022 \in correct |->
                                                  [round |-> rs[p_1022],
                                                    phase |-> phases[p_1022],
                                                    lockRound |-> lrs[p_1022],
                                                    lockValue |-> lvs[p_1022],
                                                    validRound |-> vrs[p_1022],
                                                    validValue |-> vvs[p_1022],
                                                    slot |-> slots[p_1022],
                                                    hasSlot |-> hasSlots[p_1022],
                                                    justified |->
                                                      justifieds[p_1022],
                                                    status |-> statuses[p_1022],
                                                    pending |-> pendings[p_1022],
                                                    hasPending |->
                                                      hasPendings[p_1022],
                                                    pendingStatus |->
                                                      pendingStatuses[p_1022],
                                                    decision |->
                                                      decisions_1052[p_1022],
                                                    ownPV |-> ownPVs[p_1022],
                                                    ownPC |-> ownPCs[p_1022],
                                                    pv |->
                                                      [
                                                        q_992 \in members |->
                                                          pvs[<<p_1022, q_992>>]
                                                      ],
                                                    pc |->
                                                      [
                                                        q_1002 \in members |->
                                                          pcs[
                                                            <<p_1022, q_1002>>
                                                          ]
                                                      ],
                                                    entry |->
                                                      {
                                                        (x_1018[2]):
                                                          x_1018 \in
                                                            {
                                                              x_1012 \in entries:
                                                                x_1012[1]
                                                                  = p_1022
                                                            }
                                                      }]
                                              ]
                                            IN
                                            invAt((ns), ss, hs)
                                              /\ detailRefinement_d_nodes = ns
                                              /\ detailRefinement_d_signed = ss
                                              /\ detailRefinement_d_headers = hs
                                              /\ beforeKernel
                                                = project((ns), ss)

(*
  @type: (() => Bool);
*)
inv ==
  invAt(detailRefinement_d_nodes, detailRefinement_d_signed, detailRefinement_d_headers)

(*
  @type: ((Int, { round: Int, salt: Int, value: Int, vr: Int }, Bool, Int) => Bool);
*)
detailRefinement_d_deliverHeader(detailRefinement_d_p_3292, detailRefinement_d_h_3292,
detailRefinement_d_formA_3292, detailRefinement_d_status_3292) ==
  LET (*
    @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  detailRefinement_d_vs ==
    IF detailRefinement_d_formA_3292
    THEN {
      detailRefinement_d_x_3278 \in detailRefinement_d_signed:
        (detailRefinement_d_x_3278["round"] = detailRefinement_d_h_3292["vr"]
            /\ detailRefinement_d_x_3278["kind"] = detailRefinement_d_prevote)
          /\ detailRefinement_d_x_3278["value"]
            = detailRefinement_d_h_3292["value"]
    }
    ELSE {}
  IN
  detailRefinement_d_receive(detailRefinement_d_p_3292, (detailRefinement_d_toList((detailRefinement_d_vs))),
  detailRefinement_d_h_3292, TRUE, detailRefinement_d_formA_3292, detailRefinement_d_status_3292)

(*
  @type: ((Int, Seq({ kind: Int, round: Int, signer: Int, value: Int })) => Bool);
*)
detailRefinement_d_receiveVotes(detailRefinement_d_p_3201, detailRefinement_d_vs_3201) ==
  detailRefinement_d_receive(detailRefinement_d_p_3201, detailRefinement_d_vs_3201,
  (detailRefinement_d_noHeader), FALSE, FALSE, 0)

(*
  @type: (() => Bool);
*)
detailRefinement_d_arbitraryFrame ==
  \E detailRefinement_d_p \in {
    detailRefinement_d_p_4298 \in detailRefinement_d_correct:
      detailRefinement_d_nodes[detailRefinement_d_p_4298]["phase"]
        /= detailRefinement_d_decided
  }:
    \E detailRefinement_d_a \in detailRefinement_d_signed:
      \E detailRefinement_d_b \in detailRefinement_d_signed:
        \E detailRefinement_d_c \in detailRefinement_d_signed:
          \E detailRefinement_d_d \in detailRefinement_d_signed:
            \E detailRefinement_d_e \in detailRefinement_d_signed:
              \E detailRefinement_d_len \in 0
                .. Cardinality((detailRefinement_d_members)) + 1:
                \E detailRefinement_d_h \in detailRefinement_d_headers
                  \union {(detailRefinement_d_noHeader)}:
                  \E detailRefinement_d_present \in { FALSE, TRUE }:
                    \E detailRefinement_d_formA \in { FALSE, TRUE }:
                      \E detailRefinement_d_status \in { 0, 1, 2 }:
                        Cardinality((detailRefinement_d_members)) <= 4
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
q_init == arbitraryInit

(*
  @type: ((Int, { round: Int, salt: Int, value: Int, vr: Int }, Bool, Int) => Bool);
*)
deliverHeader(p_1557, h_1557, formA_1557, status_1557) ==
  capture
    /\ detailRefinement_d_deliverHeader(p_1557, h_1557, formA_1557, status_1557)

(*
  @type: ((Int, Int, Int, Int) => Bool);
*)
detailRefinement_d_deliverCertificate(detailRefinement_d_p_3243, detailRefinement_d_r_3243,
detailRefinement_d_k_3243, detailRefinement_d_v_3243) ==
  LET (*
    @type: (() => Set({ kind: Int, round: Int, signer: Int, value: Int }));
  *)
  detailRefinement_d_vs ==
    {
      detailRefinement_d_x_3226 \in detailRefinement_d_signed:
        (detailRefinement_d_x_3226["round"] = detailRefinement_d_r_3243
            /\ detailRefinement_d_x_3226["kind"] = detailRefinement_d_k_3243)
          /\ detailRefinement_d_x_3226["value"] = detailRefinement_d_v_3243
    }
  IN
  detailRefinement_d_quorum({
      (detailRefinement_d_x_3234["signer"]):
        detailRefinement_d_x_3234 \in detailRefinement_d_vs
    })
    /\ detailRefinement_d_receiveVotes(detailRefinement_d_p_3243, (detailRefinement_d_toList((detailRefinement_d_vs))))

(*
  @type: (() => Bool);
*)
frameStep == capture /\ detailRefinement_d_arbitraryFrame

(*
  @type: (() => Bool);
*)
baseProof == proof /\ initialProjection

(*
  @type: (() => Bool);
*)
proofAtom == proof = TRUE

(*
  @type: ((Int, Int, Int, Int) => Bool);
*)
certificate(p_1593, r_1593, k_1593, v_1593) ==
  capture
    /\ detailRefinement_d_deliverCertificate(p_1593, r_1593, k_1593, v_1593)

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
baseProofAtom == baseProof = TRUE

(*
  @type: (() => Bool);
*)
q_inv == proofAtom

(*
  @type: (() => Bool);
*)
detailRefinement_d_fullStep ==
  detailRefinement_d_step \/ detailRefinement_d_arbitraryFrame

(*
  @type: (() => Bool);
*)
structuredStep == capture /\ detailRefinement_d_step

(*
  @type: (() => Bool);
*)
step == capture /\ detailRefinement_d_fullStep

(*
  @type: (() => Bool);
*)
q_step == step

================================================================================
