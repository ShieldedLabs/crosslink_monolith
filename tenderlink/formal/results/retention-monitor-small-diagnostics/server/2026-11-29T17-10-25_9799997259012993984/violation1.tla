---------------------------- MODULE counterexample ----------------------------

EXTENDS retention_combined_monitor_small

(* Constant initialization state *)
ConstInit == TRUE

(* Initial state [_transition(0)] *)
State0 ==
  didStep = FALSE
    /\ retention_combined_monitor_small_retention_combined_small_birth = 0
    /\ retention_combined_monitor_small_retention_combined_small_callbackOK
      = FALSE
    /\ retention_combined_monitor_small_retention_combined_small_dur
      = [bodies |->
          SetAsFun({ <<
              0, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >>,
            <<
              1, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >>,
            <<
              2, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >> }),
        certs |->
          SetAsFun({ <<
              0, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]
            >>,
            <<1, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>>,
            <<2, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>>,
            <<3, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>> }),
        crefs |->
          SetAsFun({ <<
              0, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              1, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              2, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >> }),
        decided |-> 0,
        h |-> 0,
        intent |->
          [birth |-> 0,
            gen |-> 0,
            hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
            i |-> -1],
        lr |-> -1,
        lv |-> 0,
        nextGen |-> 1,
        pc |-> 0,
        r |-> 0,
        refs |->
          SetAsFun({ <<
              0, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              1, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              2, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >> }),
        vr |-> -1]
    /\ retention_combined_monitor_small_retention_combined_small_outputs = {}
    /\ retention_combined_monitor_small_retention_combined_small_tags = {}
    /\ retention_combined_monitor_small_retention_combined_small_vol
      = [bodies |->
          SetAsFun({ <<
              0, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >>,
            <<
              1, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >>,
            <<
              2, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >> }),
        certs |->
          SetAsFun({ <<
              0, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]
            >>,
            <<1, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>>,
            <<2, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>>,
            <<3, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>> }),
        crefs |->
          SetAsFun({ <<
              0, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              1, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              2, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >> }),
        decided |-> 0,
        h |-> 0,
        intent |->
          [birth |-> 0,
            gen |-> 0,
            hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
            i |-> -1],
        lr |-> -1,
        lv |-> 0,
        nextGen |-> 1,
        pc |-> 0,
        r |-> 0,
        refs |->
          SetAsFun({ <<
              0, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              1, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              2, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >> }),
        vr |-> -1]

(* State1 [_transition(0)] *)
State1 ==
  didStep = TRUE
    /\ retention_combined_monitor_small_retention_combined_small_birth = 1
    /\ retention_combined_monitor_small_retention_combined_small_callbackOK
      = FALSE
    /\ retention_combined_monitor_small_retention_combined_small_dur
      = [bodies |->
          SetAsFun({ <<
              0, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >>,
            <<
              1, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >>,
            <<
              2, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >> }),
        certs |->
          SetAsFun({ <<
              0, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]
            >>,
            <<1, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>>,
            <<2, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>>,
            <<3, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>> }),
        crefs |->
          SetAsFun({ <<
              0, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              1, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              2, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >> }),
        decided |-> 0,
        h |-> 0,
        intent |->
          [birth |-> 0,
            gen |-> 0,
            hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
            i |-> -1],
        lr |-> -1,
        lv |-> 0,
        nextGen |-> 1,
        pc |-> 0,
        r |-> 0,
        refs |->
          SetAsFun({ <<
              0, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              1, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              2, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >> }),
        vr |-> -1]
    /\ retention_combined_monitor_small_retention_combined_small_outputs = {}
    /\ retention_combined_monitor_small_retention_combined_small_tags = {}
    /\ retention_combined_monitor_small_retention_combined_small_vol
      = [bodies |->
          SetAsFun({ <<
              0, [birth |-> 1,
                gen |-> 1,
                hdr |-> [h |-> 0, r |-> 0, salt |-> 1, v |-> 1],
                status |-> 1]
            >>,
            <<
              1, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >>,
            <<
              2, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                status |-> 0]
            >> }),
        certs |->
          SetAsFun({ <<
              0, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]
            >>,
            <<1, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>>,
            <<2, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>>,
            <<3, [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0]>> }),
        crefs |->
          SetAsFun({ <<
              0, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              1, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              2, [digest |->
                  [h |-> -1, kind |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >> }),
        decided |-> 0,
        h |-> 0,
        intent |->
          [birth |-> 0,
            gen |-> 0,
            hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
            i |-> -1],
        lr |-> -1,
        lv |-> 0,
        nextGen |-> 2,
        pc |-> 0,
        r |-> 0,
        refs |->
          SetAsFun({ <<
              0, [birth |-> 1,
                gen |-> 1,
                hdr |-> [h |-> 0, r |-> 0, salt |-> 1, v |-> 1],
                i |-> 0]
            >>,
            <<
              1, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >>,
            <<
              2, [birth |-> 0,
                gen |-> 0,
                hdr |-> [h |-> -1, r |-> -1, salt |-> 0, v |-> 0],
                i |-> -1]
            >> }),
        vr |-> -1]

(* The following formula holds true in the last state and violates the invariant *)
InvariantViolation ==
  ~((~didStep
    \/ (((retention_combined_monitor_small_retention_combined_small_vol["h"]
            \in {0}
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "r"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "r"
            ]
              <= 1)
          /\ (1
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "nextGen"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "nextGen"
            ]
              <= 4)
          /\ DOMAIN (retention_combined_monitor_small_retention_combined_small_vol[
            "bodies"
          ])
            = { 0, 1, 2 }
          /\ DOMAIN (retention_combined_monitor_small_retention_combined_small_vol[
            "certs"
          ])
            = { 0, 1, 2, 3 }
          /\ (\A retention_combined_monitor_small_retention_combined_small_i_2634_3 \in
          { 0, 1, 2, 3 }:
            (-1
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "certs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2634_3
                  ][
                    "h"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "certs"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2634_3
                ][
                  "h"
                ]
                  <= 0)
              /\ (-1
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "certs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2634_3
                  ][
                    "r"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "certs"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2634_3
                ][
                  "r"
                ]
                  <= 1)
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "certs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2634_3
                  ][
                    "v"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "certs"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2634_3
                ][
                  "v"
                ]
                  <= 3)
              /\ (-1
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "certs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2634_3
                  ][
                    "kind"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "certs"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2634_3
                ][
                  "kind"
                ]
                  <= 2)
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "certs"
              ][
                retention_combined_monitor_small_retention_combined_small_i_2634_3
              ][
                "salt"
              ]
                \in { 0, 1 })
          /\ DOMAIN (retention_combined_monitor_small_retention_combined_small_vol[
            "refs"
          ])
            = { 0, 1, 2 }
          /\ DOMAIN (retention_combined_monitor_small_retention_combined_small_vol[
            "crefs"
          ])
            = { 0, 1, 2 }
          /\ (\A retention_combined_monitor_small_retention_combined_small_i_2692_3 \in
          { 0, 1, 2 }:
            ((-1
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "bodies"
                    ][
                      retention_combined_monitor_small_retention_combined_small_i_2692_3
                    ][
                      "hdr"
                    ][
                      "h"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_3
                  ][
                    "hdr"
                  ][
                    "h"
                  ]
                    <= 0)
                /\ (-1
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "bodies"
                    ][
                      retention_combined_monitor_small_retention_combined_small_i_2692_3
                    ][
                      "hdr"
                    ][
                      "r"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_3
                  ][
                    "hdr"
                  ][
                    "r"
                  ]
                    <= 1)
                /\ (0
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "bodies"
                    ][
                      retention_combined_monitor_small_retention_combined_small_i_2692_3
                    ][
                      "hdr"
                    ][
                      "v"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_3
                  ][
                    "hdr"
                  ][
                    "v"
                  ]
                    <= 3)
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "bodies"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2692_3
                ][
                  "hdr"
                ][
                  "salt"
                ]
                  \in { 0, 1 })
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_3
                  ][
                    "gen"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "bodies"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2692_3
                ][
                  "gen"
                ]
                  <= 3)
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_3
                  ][
                    "birth"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "bodies"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2692_3
                ][
                  "birth"
                ]
                  <= 3)
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_3
                  ][
                    "status"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "bodies"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2692_3
                ][
                  "status"
                ]
                  <= 2))
          /\ (\A retention_combined_monitor_small_retention_combined_small_k_2723_3 \in
          { 0, 1, 2 }:
            ((-1
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "i"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "i"
                  ]
                    <= 2)
                /\ ((-1
                      <= retention_combined_monitor_small_retention_combined_small_vol[
                        "refs"
                      ][
                        retention_combined_monitor_small_retention_combined_small_k_2723_3
                      ][
                        "hdr"
                      ][
                        "h"
                      ]
                    /\ retention_combined_monitor_small_retention_combined_small_vol[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "hdr"
                    ][
                      "h"
                    ]
                      <= 0)
                  /\ (-1
                      <= retention_combined_monitor_small_retention_combined_small_vol[
                        "refs"
                      ][
                        retention_combined_monitor_small_retention_combined_small_k_2723_3
                      ][
                        "hdr"
                      ][
                        "r"
                      ]
                    /\ retention_combined_monitor_small_retention_combined_small_vol[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "hdr"
                    ][
                      "r"
                    ]
                      <= 1)
                  /\ (0
                      <= retention_combined_monitor_small_retention_combined_small_vol[
                        "refs"
                      ][
                        retention_combined_monitor_small_retention_combined_small_k_2723_3
                      ][
                        "hdr"
                      ][
                        "v"
                      ]
                    /\ retention_combined_monitor_small_retention_combined_small_vol[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "hdr"
                    ][
                      "v"
                    ]
                      <= 3)
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "hdr"
                  ][
                    "salt"
                  ]
                    \in { 0, 1 })
                /\ (0
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "gen"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "gen"
                  ]
                    <= 3)
                /\ (0
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "birth"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "birth"
                  ]
                    <= 3))
              /\ (-1
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "i"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "crefs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_2723_3
                ][
                  "i"
                ]
                  <= 3)
              /\ ((-1
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "crefs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "digest"
                    ][
                      "h"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "digest"
                  ][
                    "h"
                  ]
                    <= 0)
                /\ (-1
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "crefs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "digest"
                    ][
                      "r"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "digest"
                  ][
                    "r"
                  ]
                    <= 1)
                /\ (0
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "crefs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "digest"
                    ][
                      "v"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "digest"
                  ][
                    "v"
                  ]
                    <= 3)
                /\ (-1
                    <= retention_combined_monitor_small_retention_combined_small_vol[
                      "crefs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_3
                    ][
                      "digest"
                    ][
                      "kind"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_3
                  ][
                    "digest"
                  ][
                    "kind"
                  ]
                    <= 2)
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "crefs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_2723_3
                ][
                  "digest"
                ][
                  "salt"
                ]
                  \in { 0, 1 }))
          /\ ((-1
                <= retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "i"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "i"
              ]
                <= 2)
            /\ ((-1
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "intent"
                  ][
                    "hdr"
                  ][
                    "h"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "hdr"
                ][
                  "h"
                ]
                  <= 0)
              /\ (-1
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "intent"
                  ][
                    "hdr"
                  ][
                    "r"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "hdr"
                ][
                  "r"
                ]
                  <= 1)
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "intent"
                  ][
                    "hdr"
                  ][
                    "v"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "hdr"
                ][
                  "v"
                ]
                  <= 3)
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "hdr"
              ][
                "salt"
              ]
                \in { 0, 1 })
            /\ (0
                <= retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "gen"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "gen"
              ]
                <= 3)
            /\ (0
                <= retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "birth"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "birth"
              ]
                <= 3))
          /\ (-1
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "lr"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "lr"
            ]
              <= 1)
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "lv"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "lv"
            ]
              <= 3)
          /\ (-1
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "vr"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "vr"
            ]
              <= 1)
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "decided"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "decided"
            ]
              <= 3)
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "pc"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "pc"
            ]
              <= 3))
        /\ (retention_combined_monitor_small_retention_combined_small_dur["h"]
            \in {0}
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "r"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "r"
            ]
              <= 1)
          /\ (1
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "nextGen"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "nextGen"
            ]
              <= 4)
          /\ DOMAIN (retention_combined_monitor_small_retention_combined_small_dur[
            "bodies"
          ])
            = { 0, 1, 2 }
          /\ DOMAIN (retention_combined_monitor_small_retention_combined_small_dur[
            "certs"
          ])
            = { 0, 1, 2, 3 }
          /\ (\A retention_combined_monitor_small_retention_combined_small_i_2634_4 \in
          { 0, 1, 2, 3 }:
            (-1
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "certs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2634_4
                  ][
                    "h"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "certs"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2634_4
                ][
                  "h"
                ]
                  <= 0)
              /\ (-1
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "certs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2634_4
                  ][
                    "r"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "certs"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2634_4
                ][
                  "r"
                ]
                  <= 1)
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "certs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2634_4
                  ][
                    "v"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "certs"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2634_4
                ][
                  "v"
                ]
                  <= 3)
              /\ (-1
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "certs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2634_4
                  ][
                    "kind"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "certs"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2634_4
                ][
                  "kind"
                ]
                  <= 2)
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "certs"
              ][
                retention_combined_monitor_small_retention_combined_small_i_2634_4
              ][
                "salt"
              ]
                \in { 0, 1 })
          /\ DOMAIN (retention_combined_monitor_small_retention_combined_small_dur[
            "refs"
          ])
            = { 0, 1, 2 }
          /\ DOMAIN (retention_combined_monitor_small_retention_combined_small_dur[
            "crefs"
          ])
            = { 0, 1, 2 }
          /\ (\A retention_combined_monitor_small_retention_combined_small_i_2692_4 \in
          { 0, 1, 2 }:
            ((-1
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "bodies"
                    ][
                      retention_combined_monitor_small_retention_combined_small_i_2692_4
                    ][
                      "hdr"
                    ][
                      "h"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_4
                  ][
                    "hdr"
                  ][
                    "h"
                  ]
                    <= 0)
                /\ (-1
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "bodies"
                    ][
                      retention_combined_monitor_small_retention_combined_small_i_2692_4
                    ][
                      "hdr"
                    ][
                      "r"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_4
                  ][
                    "hdr"
                  ][
                    "r"
                  ]
                    <= 1)
                /\ (0
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "bodies"
                    ][
                      retention_combined_monitor_small_retention_combined_small_i_2692_4
                    ][
                      "hdr"
                    ][
                      "v"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_4
                  ][
                    "hdr"
                  ][
                    "v"
                  ]
                    <= 3)
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "bodies"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2692_4
                ][
                  "hdr"
                ][
                  "salt"
                ]
                  \in { 0, 1 })
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_4
                  ][
                    "gen"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "bodies"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2692_4
                ][
                  "gen"
                ]
                  <= 3)
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_4
                  ][
                    "birth"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "bodies"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2692_4
                ][
                  "birth"
                ]
                  <= 3)
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "bodies"
                  ][
                    retention_combined_monitor_small_retention_combined_small_i_2692_4
                  ][
                    "status"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "bodies"
                ][
                  retention_combined_monitor_small_retention_combined_small_i_2692_4
                ][
                  "status"
                ]
                  <= 2))
          /\ (\A retention_combined_monitor_small_retention_combined_small_k_2723_4 \in
          { 0, 1, 2 }:
            ((-1
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "i"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "i"
                  ]
                    <= 2)
                /\ ((-1
                      <= retention_combined_monitor_small_retention_combined_small_dur[
                        "refs"
                      ][
                        retention_combined_monitor_small_retention_combined_small_k_2723_4
                      ][
                        "hdr"
                      ][
                        "h"
                      ]
                    /\ retention_combined_monitor_small_retention_combined_small_dur[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "hdr"
                    ][
                      "h"
                    ]
                      <= 0)
                  /\ (-1
                      <= retention_combined_monitor_small_retention_combined_small_dur[
                        "refs"
                      ][
                        retention_combined_monitor_small_retention_combined_small_k_2723_4
                      ][
                        "hdr"
                      ][
                        "r"
                      ]
                    /\ retention_combined_monitor_small_retention_combined_small_dur[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "hdr"
                    ][
                      "r"
                    ]
                      <= 1)
                  /\ (0
                      <= retention_combined_monitor_small_retention_combined_small_dur[
                        "refs"
                      ][
                        retention_combined_monitor_small_retention_combined_small_k_2723_4
                      ][
                        "hdr"
                      ][
                        "v"
                      ]
                    /\ retention_combined_monitor_small_retention_combined_small_dur[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "hdr"
                    ][
                      "v"
                    ]
                      <= 3)
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "hdr"
                  ][
                    "salt"
                  ]
                    \in { 0, 1 })
                /\ (0
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "gen"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "gen"
                  ]
                    <= 3)
                /\ (0
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "refs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "birth"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "birth"
                  ]
                    <= 3))
              /\ (-1
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "i"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "crefs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_2723_4
                ][
                  "i"
                ]
                  <= 3)
              /\ ((-1
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "crefs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "digest"
                    ][
                      "h"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "digest"
                  ][
                    "h"
                  ]
                    <= 0)
                /\ (-1
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "crefs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "digest"
                    ][
                      "r"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "digest"
                  ][
                    "r"
                  ]
                    <= 1)
                /\ (0
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "crefs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "digest"
                    ][
                      "v"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "digest"
                  ][
                    "v"
                  ]
                    <= 3)
                /\ (-1
                    <= retention_combined_monitor_small_retention_combined_small_dur[
                      "crefs"
                    ][
                      retention_combined_monitor_small_retention_combined_small_k_2723_4
                    ][
                      "digest"
                    ][
                      "kind"
                    ]
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "crefs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_2723_4
                  ][
                    "digest"
                  ][
                    "kind"
                  ]
                    <= 2)
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "crefs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_2723_4
                ][
                  "digest"
                ][
                  "salt"
                ]
                  \in { 0, 1 }))
          /\ ((-1
                <= retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "i"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "i"
              ]
                <= 2)
            /\ ((-1
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "intent"
                  ][
                    "hdr"
                  ][
                    "h"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "hdr"
                ][
                  "h"
                ]
                  <= 0)
              /\ (-1
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "intent"
                  ][
                    "hdr"
                  ][
                    "r"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "hdr"
                ][
                  "r"
                ]
                  <= 1)
              /\ (0
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "intent"
                  ][
                    "hdr"
                  ][
                    "v"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "hdr"
                ][
                  "v"
                ]
                  <= 3)
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "hdr"
              ][
                "salt"
              ]
                \in { 0, 1 })
            /\ (0
                <= retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "gen"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "gen"
              ]
                <= 3)
            /\ (0
                <= retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "birth"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "birth"
              ]
                <= 3))
          /\ (-1
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "lr"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "lr"
            ]
              <= 1)
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "lv"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "lv"
            ]
              <= 3)
          /\ (-1
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "vr"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "vr"
            ]
              <= 1)
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "decided"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "decided"
            ]
              <= 3)
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "pc"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "pc"
            ]
              <= 3))
        /\ (0 <= retention_combined_monitor_small_retention_combined_small_birth
          /\ retention_combined_monitor_small_retention_combined_small_birth
            <= 3)
        /\ (\A t_v_1 \in retention_combined_monitor_small_retention_combined_small_tags:
          t_v_1
            \in {
              ([h |->
                  retention_combined_monitor_small_retention_combined_small_t_2477_2[
                    1
                  ],
                hdr |->
                  [h |->
                      retention_combined_monitor_small_retention_combined_small_t_2477_2[
                        1
                      ],
                    r |->
                      retention_combined_monitor_small_retention_combined_small_t_2477_2[
                        2
                      ],
                    v |->
                      retention_combined_monitor_small_retention_combined_small_t_2477_2[
                        3
                      ],
                    salt |->
                      retention_combined_monitor_small_retention_combined_small_t_2477_2[
                        4
                      ]],
                gen |->
                  retention_combined_monitor_small_retention_combined_small_t_2477_2[
                    5
                  ],
                birth |->
                  retention_combined_monitor_small_retention_combined_small_t_2477_2[
                    6
                  ]]):
                retention_combined_monitor_small_retention_combined_small_t_2477_2 \in
                  {
                    (<<t_p_1, t_q_1, t_r_1, t_s_1, t_t_1, t_u_1>>):
                      t_p_1 \in {0},
                      t_q_1 \in 0 .. 1,
                      t_r_1 \in { 1, 2, 3 },
                      t_s_1 \in { 0, 1 },
                      t_t_1 \in 1 .. 3,
                      t_u_1 \in 1 .. 3
                  }
            })
        /\ (\A t_10_1 \in retention_combined_monitor_small_retention_combined_small_outputs:
          t_10_1
            \in {
              ([h |->
                  retention_combined_monitor_small_retention_combined_small_t_2508_2[
                    1
                  ],
                r |->
                  retention_combined_monitor_small_retention_combined_small_t_2508_2[
                    2
                  ],
                v |->
                  retention_combined_monitor_small_retention_combined_small_t_2508_2[
                    3
                  ],
                kind |->
                  retention_combined_monitor_small_retention_combined_small_t_2508_2[
                    4
                  ]]):
                retention_combined_monitor_small_retention_combined_small_t_2508_2 \in
                  {
                    (<<t_w_1, t_x_1, t_y_1, t_z_1>>):
                      t_w_1 \in {0},
                      t_x_1 \in 0 .. 1,
                      t_y_1 \in { 1, 2, 3 },
                      t_z_1 \in { 0, 1 }
                  }
            })
        /\ retention_combined_monitor_small_retention_combined_small_callbackOK
        /\ ((0
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "h"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "h"
            ]
              <= 0)
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "r"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "r"
            ]
              <= 1)
          /\ (1
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "nextGen"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "nextGen"
            ]
              <= 4)
          /\ (\A retention_combined_monitor_small_retention_combined_small_k_2946_3 \in
          { 0, 1, 2 }:
            LET retention_combined_monitor_small_retention_combined_small_s_si_15 ==
              retention_combined_monitor_small_retention_combined_small_vol[
                "refs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_2946_3
              ]
            IN
            (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                "i"
              ]
                < 0
              \/ ((retention_combined_monitor_small_retention_combined_small_s_si_15)[
                  "i"
                ]
                  \in { 0, 1, 2 }
                /\ (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                  "hdr"
                ][
                  "h"
                ]
                  = retention_combined_monitor_small_retention_combined_small_vol[
                    "h"
                  ]
                /\ (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                  "gen"
                ]
                  > 0
                /\ (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                  "gen"
                ]
                  < retention_combined_monitor_small_retention_combined_small_vol[
                    "nextGen"
                  ]
                /\ ((retention_combined_monitor_small_retention_combined_small_s_si_15)[
                    "birth"
                  ]
                    > 0
                  /\ (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                    "birth"
                  ]
                    <= retention_combined_monitor_small_retention_combined_small_birth)
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "bodies"
                ][
                  (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                    "i"
                  ]
                ][
                  "hdr"
                ]
                  = (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                    "hdr"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "bodies"
                ][
                  (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                    "i"
                  ]
                ][
                  "gen"
                ]
                  = (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                    "gen"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "bodies"
                ][
                  (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                    "i"
                  ]
                ][
                  "birth"
                ]
                  = (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                    "birth"
                  ]
                /\ ((retention_combined_monitor_small_retention_combined_small_vol[
                      "bodies"
                    ][
                      (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                        "i"
                      ]
                    ][
                      "status"
                    ]
                      = 0
                    \/ (retention_combined_monitor_small_retention_combined_small_vol[
                        "bodies"
                      ][
                        (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                          "i"
                        ]
                      ][
                        "status"
                      ]
                        = 1
                      /\ (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                        "hdr"
                      ][
                        "v"
                      ]
                        \in { 1, 2 }))
                  \/ (retention_combined_monitor_small_retention_combined_small_vol[
                      "bodies"
                    ][
                      (retention_combined_monitor_small_retention_combined_small_s_si_15)[
                        "i"
                      ]
                    ][
                      "status"
                    ]
                      = 2
                    /\ ~((retention_combined_monitor_small_retention_combined_small_s_si_15)[
                      "hdr"
                    ][
                      "v"
                    ]
                      \in { 1, 2 })))))
          /\ (\A retention_combined_monitor_small_retention_combined_small_k_2988_3 \in
          { 0, 1, 2 }:
            LET retention_combined_monitor_small_retention_combined_small_c_si_8 ==
              retention_combined_monitor_small_retention_combined_small_vol[
                "crefs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_2988_3
              ]
            IN
            (retention_combined_monitor_small_retention_combined_small_c_si_8)[
                "i"
              ]
                < 0
              \/ (((retention_combined_monitor_small_retention_combined_small_c_si_8)[
                    "i"
                  ]
                    \in { 0, 1, 2, 3 }
                  /\ retention_combined_monitor_small_retention_combined_small_vol[
                    "certs"
                  ][
                    (retention_combined_monitor_small_retention_combined_small_c_si_8)[
                      "i"
                    ]
                  ]
                    = (retention_combined_monitor_small_retention_combined_small_c_si_8)[
                      "digest"
                    ])
                /\ (retention_combined_monitor_small_retention_combined_small_c_si_8)[
                  "digest"
                ][
                  "h"
                ]
                  = retention_combined_monitor_small_retention_combined_small_vol[
                    "h"
                  ]))
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
              "refs"
            ][
              0
            ][
              "i"
            ]
              < 0
            \/ retention_combined_monitor_small_retention_combined_small_vol[
              "refs"
            ][
              0
            ][
              "hdr"
            ][
              "r"
            ]
              = retention_combined_monitor_small_retention_combined_small_vol[
                "r"
              ])
          /\ (\A retention_combined_monitor_small_retention_combined_small_k_3072_3 \in
          { 1, 2 }:
            LET retention_combined_monitor_small_retention_combined_small_s_si_16 ==
              retention_combined_monitor_small_retention_combined_small_vol[
                "refs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_3072_3
              ]
            IN
            LET retention_combined_monitor_small_retention_combined_small_c_si_9 ==
              retention_combined_monitor_small_retention_combined_small_vol[
                "crefs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_3072_3
              ]
            IN
            ((retention_combined_monitor_small_retention_combined_small_s_si_16)[
                "i"
              ]
                >= 0)
                = ((retention_combined_monitor_small_retention_combined_small_c_si_9)[
                  "i"
                ]
                  >= 0)
              /\ ((retention_combined_monitor_small_retention_combined_small_s_si_16)[
                  "i"
                ]
                  < 0
                \/ (((retention_combined_monitor_small_retention_combined_small_c_si_9)[
                      "digest"
                    ][
                      "v"
                    ]
                      = (retention_combined_monitor_small_retention_combined_small_s_si_16)[
                        "hdr"
                      ][
                        "v"
                      ]
                    /\ (retention_combined_monitor_small_retention_combined_small_c_si_9)[
                      "digest"
                    ][
                      "r"
                    ]
                      = (retention_combined_monitor_small_retention_combined_small_s_si_16)[
                        "hdr"
                      ][
                        "r"
                      ])
                  /\ (retention_combined_monitor_small_retention_combined_small_c_si_9)[
                    "digest"
                  ][
                    "kind"
                  ]
                    = retention_combined_monitor_small_retention_combined_small_k_3072_3
                      - 1)))
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
              "refs"
            ][
              1
            ][
              "i"
            ]
              < 0
            \/ (retention_combined_monitor_small_retention_combined_small_vol[
                "vr"
              ]
                = retention_combined_monitor_small_retention_combined_small_vol[
                  "refs"
                ][
                  1
                ][
                  "hdr"
                ][
                  "r"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "bodies"
              ][
                retention_combined_monitor_small_retention_combined_small_vol[
                  "refs"
                ][
                  1
                ][
                  "i"
                ]
              ][
                "status"
              ]
                = 1))
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
            "vr"
          ]
            = -1)
            = (retention_combined_monitor_small_retention_combined_small_vol[
              "refs"
            ][
              1
            ][
              "i"
            ]
              < 0)
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
              "lr"
            ]
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "vr"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "vr"
            ]
              <= retention_combined_monitor_small_retention_combined_small_vol[
                "r"
              ])
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
            "lr"
          ]
            = -1)
            = (retention_combined_monitor_small_retention_combined_small_vol[
              "lv"
            ]
              = 0)
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
              "lv"
            ]
              = 0
            \/ retention_combined_monitor_small_retention_combined_small_vol[
              "lv"
            ]
              \in { 1, 2 })
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
              "pc"
            ]
              = 0
            \/ (retention_combined_monitor_small_retention_combined_small_vol[
                "lr"
              ]
                = retention_combined_monitor_small_retention_combined_small_vol[
                  "r"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "pc"
              ]
                = retention_combined_monitor_small_retention_combined_small_vol[
                  "lv"
                ]))
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
              "decided"
            ]
              = 0
            \/ ((retention_combined_monitor_small_retention_combined_small_vol[
                  "refs"
                ][
                  2
                ][
                  "i"
                ]
                  >= 0
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "decided"
                ]
                  = retention_combined_monitor_small_retention_combined_small_vol[
                    "refs"
                  ][
                    2
                  ][
                    "hdr"
                  ][
                    "v"
                  ])
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "decided"
              ]
                \in { 1, 2 }))
          /\ (retention_combined_monitor_small_retention_combined_small_vol[
              "intent"
            ][
              "i"
            ]
              < 0
            \/ (retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "i"
              ]
                \in { 0, 1, 2 }
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "hdr"
              ][
                "h"
              ]
                = retention_combined_monitor_small_retention_combined_small_vol[
                  "h"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "hdr"
              ][
                "r"
              ]
                = retention_combined_monitor_small_retention_combined_small_vol[
                  "r"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "bodies"
              ][
                retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "i"
                ]
              ][
                "hdr"
              ]
                = retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "hdr"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "bodies"
              ][
                retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "i"
                ]
              ][
                "birth"
              ]
                = retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "birth"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "bodies"
              ][
                retention_combined_monitor_small_retention_combined_small_vol[
                  "intent"
                ][
                  "i"
                ]
              ][
                "status"
              ]
                = 1
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "gen"
              ]
                = 0
              /\ (\A retention_combined_monitor_small_retention_combined_small_k_3318_3 \in
              { 0, 1, 2 }:
                ~(retention_combined_monitor_small_retention_combined_small_vol[
                  "refs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_3318_3
                ][
                  "i"
                ]
                  = retention_combined_monitor_small_retention_combined_small_vol[
                    "intent"
                  ][
                    "i"
                  ]))))
          /\ ~({
            retention_combined_monitor_small_retention_combined_small_i_4739_6 \in
              { 0, 1, 2, 3 }:
              ~(\E retention_combined_monitor_small_retention_combined_small_k_4736_6 \in
              { 0, 1, 2 }:
                retention_combined_monitor_small_retention_combined_small_vol[
                  "crefs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_4736_6
                ][
                  "i"
                ]
                  = retention_combined_monitor_small_retention_combined_small_i_4739_6)
          }
            = {})
          /\ (\A retention_combined_monitor_small_retention_combined_small_a_3377_3 \in
          { 0, 1, 2 }:
            \A retention_combined_monitor_small_retention_combined_small_b_3375_3 \in
            { 0, 1, 2 }:
              LET retention_combined_monitor_small_retention_combined_small_s_si_17 ==
                retention_combined_monitor_small_retention_combined_small_vol[
                  "refs"
                ][
                  retention_combined_monitor_small_retention_combined_small_a_3377_3
                ]
              IN
              LET retention_combined_monitor_small_retention_combined_small_t_si_4 ==
                retention_combined_monitor_small_retention_combined_small_vol[
                  "refs"
                ][
                  retention_combined_monitor_small_retention_combined_small_b_3375_3
                ]
              IN
              (((retention_combined_monitor_small_retention_combined_small_s_si_17)[
                      "i"
                    ]
                      < 0
                    \/ (retention_combined_monitor_small_retention_combined_small_t_si_4)[
                      "i"
                    ]
                      < 0)
                  \/ ~((retention_combined_monitor_small_retention_combined_small_s_si_17)[
                    "gen"
                  ]
                    = (retention_combined_monitor_small_retention_combined_small_t_si_4)[
                      "gen"
                    ]))
                \/ ((retention_combined_monitor_small_retention_combined_small_s_si_17)[
                    "i"
                  ]
                    = (retention_combined_monitor_small_retention_combined_small_t_si_4)[
                      "i"
                    ]
                  /\ (retention_combined_monitor_small_retention_combined_small_s_si_17)[
                    "birth"
                  ]
                    = (retention_combined_monitor_small_retention_combined_small_t_si_4)[
                      "birth"
                    ])))
        /\ ((0
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "h"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "h"
            ]
              <= 0)
          /\ (0
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "r"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "r"
            ]
              <= 1)
          /\ (1
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "nextGen"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "nextGen"
            ]
              <= 4)
          /\ (\A retention_combined_monitor_small_retention_combined_small_k_2946_4 \in
          { 0, 1, 2 }:
            LET retention_combined_monitor_small_retention_combined_small_s_si_18 ==
              retention_combined_monitor_small_retention_combined_small_dur[
                "refs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_2946_4
              ]
            IN
            (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                "i"
              ]
                < 0
              \/ ((retention_combined_monitor_small_retention_combined_small_s_si_18)[
                  "i"
                ]
                  \in { 0, 1, 2 }
                /\ (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                  "hdr"
                ][
                  "h"
                ]
                  = retention_combined_monitor_small_retention_combined_small_dur[
                    "h"
                  ]
                /\ (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                  "gen"
                ]
                  > 0
                /\ (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                  "gen"
                ]
                  < retention_combined_monitor_small_retention_combined_small_dur[
                    "nextGen"
                  ]
                /\ ((retention_combined_monitor_small_retention_combined_small_s_si_18)[
                    "birth"
                  ]
                    > 0
                  /\ (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                    "birth"
                  ]
                    <= retention_combined_monitor_small_retention_combined_small_birth)
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "bodies"
                ][
                  (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                    "i"
                  ]
                ][
                  "hdr"
                ]
                  = (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                    "hdr"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "bodies"
                ][
                  (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                    "i"
                  ]
                ][
                  "gen"
                ]
                  = (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                    "gen"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "bodies"
                ][
                  (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                    "i"
                  ]
                ][
                  "birth"
                ]
                  = (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                    "birth"
                  ]
                /\ ((retention_combined_monitor_small_retention_combined_small_dur[
                      "bodies"
                    ][
                      (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                        "i"
                      ]
                    ][
                      "status"
                    ]
                      = 0
                    \/ (retention_combined_monitor_small_retention_combined_small_dur[
                        "bodies"
                      ][
                        (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                          "i"
                        ]
                      ][
                        "status"
                      ]
                        = 1
                      /\ (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                        "hdr"
                      ][
                        "v"
                      ]
                        \in { 1, 2 }))
                  \/ (retention_combined_monitor_small_retention_combined_small_dur[
                      "bodies"
                    ][
                      (retention_combined_monitor_small_retention_combined_small_s_si_18)[
                        "i"
                      ]
                    ][
                      "status"
                    ]
                      = 2
                    /\ ~((retention_combined_monitor_small_retention_combined_small_s_si_18)[
                      "hdr"
                    ][
                      "v"
                    ]
                      \in { 1, 2 })))))
          /\ (\A retention_combined_monitor_small_retention_combined_small_k_2988_4 \in
          { 0, 1, 2 }:
            LET retention_combined_monitor_small_retention_combined_small_c_si_10 ==
              retention_combined_monitor_small_retention_combined_small_dur[
                "crefs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_2988_4
              ]
            IN
            (retention_combined_monitor_small_retention_combined_small_c_si_10)[
                "i"
              ]
                < 0
              \/ (((retention_combined_monitor_small_retention_combined_small_c_si_10)[
                    "i"
                  ]
                    \in { 0, 1, 2, 3 }
                  /\ retention_combined_monitor_small_retention_combined_small_dur[
                    "certs"
                  ][
                    (retention_combined_monitor_small_retention_combined_small_c_si_10)[
                      "i"
                    ]
                  ]
                    = (retention_combined_monitor_small_retention_combined_small_c_si_10)[
                      "digest"
                    ])
                /\ (retention_combined_monitor_small_retention_combined_small_c_si_10)[
                  "digest"
                ][
                  "h"
                ]
                  = retention_combined_monitor_small_retention_combined_small_dur[
                    "h"
                  ]))
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
              "refs"
            ][
              0
            ][
              "i"
            ]
              < 0
            \/ retention_combined_monitor_small_retention_combined_small_dur[
              "refs"
            ][
              0
            ][
              "hdr"
            ][
              "r"
            ]
              = retention_combined_monitor_small_retention_combined_small_dur[
                "r"
              ])
          /\ (\A retention_combined_monitor_small_retention_combined_small_k_3072_4 \in
          { 1, 2 }:
            LET retention_combined_monitor_small_retention_combined_small_s_si_19 ==
              retention_combined_monitor_small_retention_combined_small_dur[
                "refs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_3072_4
              ]
            IN
            LET retention_combined_monitor_small_retention_combined_small_c_si_11 ==
              retention_combined_monitor_small_retention_combined_small_dur[
                "crefs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_3072_4
              ]
            IN
            ((retention_combined_monitor_small_retention_combined_small_s_si_19)[
                "i"
              ]
                >= 0)
                = ((retention_combined_monitor_small_retention_combined_small_c_si_11)[
                  "i"
                ]
                  >= 0)
              /\ ((retention_combined_monitor_small_retention_combined_small_s_si_19)[
                  "i"
                ]
                  < 0
                \/ (((retention_combined_monitor_small_retention_combined_small_c_si_11)[
                      "digest"
                    ][
                      "v"
                    ]
                      = (retention_combined_monitor_small_retention_combined_small_s_si_19)[
                        "hdr"
                      ][
                        "v"
                      ]
                    /\ (retention_combined_monitor_small_retention_combined_small_c_si_11)[
                      "digest"
                    ][
                      "r"
                    ]
                      = (retention_combined_monitor_small_retention_combined_small_s_si_19)[
                        "hdr"
                      ][
                        "r"
                      ])
                  /\ (retention_combined_monitor_small_retention_combined_small_c_si_11)[
                    "digest"
                  ][
                    "kind"
                  ]
                    = retention_combined_monitor_small_retention_combined_small_k_3072_4
                      - 1)))
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
              "refs"
            ][
              1
            ][
              "i"
            ]
              < 0
            \/ (retention_combined_monitor_small_retention_combined_small_dur[
                "vr"
              ]
                = retention_combined_monitor_small_retention_combined_small_dur[
                  "refs"
                ][
                  1
                ][
                  "hdr"
                ][
                  "r"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "bodies"
              ][
                retention_combined_monitor_small_retention_combined_small_dur[
                  "refs"
                ][
                  1
                ][
                  "i"
                ]
              ][
                "status"
              ]
                = 1))
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
            "vr"
          ]
            = -1)
            = (retention_combined_monitor_small_retention_combined_small_dur[
              "refs"
            ][
              1
            ][
              "i"
            ]
              < 0)
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
              "lr"
            ]
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "vr"
              ]
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "vr"
            ]
              <= retention_combined_monitor_small_retention_combined_small_dur[
                "r"
              ])
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
            "lr"
          ]
            = -1)
            = (retention_combined_monitor_small_retention_combined_small_dur[
              "lv"
            ]
              = 0)
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
              "lv"
            ]
              = 0
            \/ retention_combined_monitor_small_retention_combined_small_dur[
              "lv"
            ]
              \in { 1, 2 })
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
              "pc"
            ]
              = 0
            \/ (retention_combined_monitor_small_retention_combined_small_dur[
                "lr"
              ]
                = retention_combined_monitor_small_retention_combined_small_dur[
                  "r"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "pc"
              ]
                = retention_combined_monitor_small_retention_combined_small_dur[
                  "lv"
                ]))
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
              "decided"
            ]
              = 0
            \/ ((retention_combined_monitor_small_retention_combined_small_dur[
                  "refs"
                ][
                  2
                ][
                  "i"
                ]
                  >= 0
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "decided"
                ]
                  = retention_combined_monitor_small_retention_combined_small_dur[
                    "refs"
                  ][
                    2
                  ][
                    "hdr"
                  ][
                    "v"
                  ])
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "decided"
              ]
                \in { 1, 2 }))
          /\ (retention_combined_monitor_small_retention_combined_small_dur[
              "intent"
            ][
              "i"
            ]
              < 0
            \/ (retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "i"
              ]
                \in { 0, 1, 2 }
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "hdr"
              ][
                "h"
              ]
                = retention_combined_monitor_small_retention_combined_small_dur[
                  "h"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "hdr"
              ][
                "r"
              ]
                = retention_combined_monitor_small_retention_combined_small_dur[
                  "r"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "bodies"
              ][
                retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "i"
                ]
              ][
                "hdr"
              ]
                = retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "hdr"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "bodies"
              ][
                retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "i"
                ]
              ][
                "birth"
              ]
                = retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "birth"
                ]
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "bodies"
              ][
                retention_combined_monitor_small_retention_combined_small_dur[
                  "intent"
                ][
                  "i"
                ]
              ][
                "status"
              ]
                = 1
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "gen"
              ]
                = 0
              /\ (\A retention_combined_monitor_small_retention_combined_small_k_3318_4 \in
              { 0, 1, 2 }:
                ~(retention_combined_monitor_small_retention_combined_small_dur[
                  "refs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_3318_4
                ][
                  "i"
                ]
                  = retention_combined_monitor_small_retention_combined_small_dur[
                    "intent"
                  ][
                    "i"
                  ]))))
          /\ ~({
            retention_combined_monitor_small_retention_combined_small_i_4739_7 \in
              { 0, 1, 2, 3 }:
              ~(\E retention_combined_monitor_small_retention_combined_small_k_4736_7 \in
              { 0, 1, 2 }:
                retention_combined_monitor_small_retention_combined_small_dur[
                  "crefs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_4736_7
                ][
                  "i"
                ]
                  = retention_combined_monitor_small_retention_combined_small_i_4739_7)
          }
            = {})
          /\ (\A retention_combined_monitor_small_retention_combined_small_a_3377_4 \in
          { 0, 1, 2 }:
            \A retention_combined_monitor_small_retention_combined_small_b_3375_4 \in
            { 0, 1, 2 }:
              LET retention_combined_monitor_small_retention_combined_small_s_si_20 ==
                retention_combined_monitor_small_retention_combined_small_dur[
                  "refs"
                ][
                  retention_combined_monitor_small_retention_combined_small_a_3377_4
                ]
              IN
              LET retention_combined_monitor_small_retention_combined_small_t_si_5 ==
                retention_combined_monitor_small_retention_combined_small_dur[
                  "refs"
                ][
                  retention_combined_monitor_small_retention_combined_small_b_3375_4
                ]
              IN
              (((retention_combined_monitor_small_retention_combined_small_s_si_20)[
                      "i"
                    ]
                      < 0
                    \/ (retention_combined_monitor_small_retention_combined_small_t_si_5)[
                      "i"
                    ]
                      < 0)
                  \/ ~((retention_combined_monitor_small_retention_combined_small_s_si_20)[
                    "gen"
                  ]
                    = (retention_combined_monitor_small_retention_combined_small_t_si_5)[
                      "gen"
                    ]))
                \/ ((retention_combined_monitor_small_retention_combined_small_s_si_20)[
                    "i"
                  ]
                    = (retention_combined_monitor_small_retention_combined_small_t_si_5)[
                      "i"
                    ]
                  /\ (retention_combined_monitor_small_retention_combined_small_s_si_20)[
                    "birth"
                  ]
                    = (retention_combined_monitor_small_retention_combined_small_t_si_5)[
                      "birth"
                    ])))
        /\ (\A retention_combined_monitor_small_retention_combined_small_t_3434_2 \in
        retention_combined_monitor_small_retention_combined_small_tags:
          (retention_combined_monitor_small_retention_combined_small_t_3434_2[
                "birth"
              ]
                <= retention_combined_monitor_small_retention_combined_small_birth
              /\ (retention_combined_monitor_small_retention_combined_small_vol[
                  "h"
                ]
                  >= retention_combined_monitor_small_retention_combined_small_t_3434_2[
                    "h"
                  ]
                /\ (~(retention_combined_monitor_small_retention_combined_small_vol[
                    "h"
                  ]
                    = retention_combined_monitor_small_retention_combined_small_t_3434_2[
                      "h"
                    ])
                  \/ (retention_combined_monitor_small_retention_combined_small_vol[
                      "nextGen"
                    ]
                      > retention_combined_monitor_small_retention_combined_small_t_3434_2[
                        "gen"
                      ]
                    /\ (\A retention_combined_monitor_small_retention_combined_small_k_7098_3 \in
                    { 0, 1, 2 }:
                      LET retention_combined_monitor_small_retention_combined_small_s_si_21 ==
                        retention_combined_monitor_small_retention_combined_small_vol[
                          "refs"
                        ][
                          retention_combined_monitor_small_retention_combined_small_k_7098_3
                        ]
                      IN
                      ((retention_combined_monitor_small_retention_combined_small_s_si_21)[
                            "i"
                          ]
                            < 0
                          \/ ~((retention_combined_monitor_small_retention_combined_small_s_si_21)[
                            "gen"
                          ]
                            = retention_combined_monitor_small_retention_combined_small_t_3434_2[
                              "gen"
                            ]))
                        \/ ((retention_combined_monitor_small_retention_combined_small_s_si_21)[
                            "birth"
                          ]
                            = retention_combined_monitor_small_retention_combined_small_t_3434_2[
                              "birth"
                            ]
                          /\ (retention_combined_monitor_small_retention_combined_small_s_si_21)[
                            "hdr"
                          ]
                            = retention_combined_monitor_small_retention_combined_small_t_3434_2[
                              "hdr"
                            ]))))))
            /\ (retention_combined_monitor_small_retention_combined_small_dur[
                "h"
              ]
                >= retention_combined_monitor_small_retention_combined_small_t_3434_2[
                  "h"
                ]
              /\ (~(retention_combined_monitor_small_retention_combined_small_dur[
                  "h"
                ]
                  = retention_combined_monitor_small_retention_combined_small_t_3434_2[
                    "h"
                  ])
                \/ (retention_combined_monitor_small_retention_combined_small_dur[
                    "nextGen"
                  ]
                    > retention_combined_monitor_small_retention_combined_small_t_3434_2[
                      "gen"
                    ]
                  /\ (\A retention_combined_monitor_small_retention_combined_small_k_7098_4 \in
                  { 0, 1, 2 }:
                    LET retention_combined_monitor_small_retention_combined_small_s_si_22 ==
                      retention_combined_monitor_small_retention_combined_small_dur[
                        "refs"
                      ][
                        retention_combined_monitor_small_retention_combined_small_k_7098_4
                      ]
                    IN
                    ((retention_combined_monitor_small_retention_combined_small_s_si_22)[
                          "i"
                        ]
                          < 0
                        \/ ~((retention_combined_monitor_small_retention_combined_small_s_si_22)[
                          "gen"
                        ]
                          = retention_combined_monitor_small_retention_combined_small_t_3434_2[
                            "gen"
                          ]))
                      \/ ((retention_combined_monitor_small_retention_combined_small_s_si_22)[
                          "birth"
                        ]
                          = retention_combined_monitor_small_retention_combined_small_t_3434_2[
                            "birth"
                          ]
                        /\ (retention_combined_monitor_small_retention_combined_small_s_si_22)[
                          "hdr"
                        ]
                          = retention_combined_monitor_small_retention_combined_small_t_3434_2[
                            "hdr"
                          ]))))))
        /\ (\A retention_combined_monitor_small_retention_combined_small_o_3443_2 \in
        retention_combined_monitor_small_retention_combined_small_outputs:
          retention_combined_monitor_small_retention_combined_small_o_3443_2[
            "v"
          ]
            \in { 1, 2 })
        /\ (\A retention_combined_monitor_small_retention_combined_small_a_3488_2 \in
        retention_combined_monitor_small_retention_combined_small_outputs:
          \A retention_combined_monitor_small_retention_combined_small_b_3486_2 \in
          retention_combined_monitor_small_retention_combined_small_outputs:
            ((~(retention_combined_monitor_small_retention_combined_small_a_3488_2[
                    "h"
                  ]
                    = retention_combined_monitor_small_retention_combined_small_b_3486_2[
                      "h"
                    ])
                  \/ ~(retention_combined_monitor_small_retention_combined_small_a_3488_2[
                    "kind"
                  ]
                    = retention_combined_monitor_small_retention_combined_small_b_3486_2[
                      "kind"
                    ]))
                \/ (retention_combined_monitor_small_retention_combined_small_a_3488_2[
                    "kind"
                  ]
                    = 0
                  /\ ~(retention_combined_monitor_small_retention_combined_small_a_3488_2[
                    "r"
                  ]
                    = retention_combined_monitor_small_retention_combined_small_b_3486_2[
                      "r"
                    ])))
              \/ retention_combined_monitor_small_retention_combined_small_a_3488_2[
                "v"
              ]
                = retention_combined_monitor_small_retention_combined_small_b_3486_2[
                  "v"
                ]))
      /\ ((\A retention_combined_monitor_small_retention_combined_small_k_3536_3 \in
        { 0, 1, 2 }:
          retention_combined_monitor_small_retention_combined_small_vol["refs"][
              retention_combined_monitor_small_retention_combined_small_k_3536_3
            ][
              "i"
            ]
              < 0
            \/ ((0
                  <= retention_combined_monitor_small_retention_combined_small_vol[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_3536_3
                  ][
                    "hdr"
                  ][
                    "r"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_vol[
                  "refs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_3536_3
                ][
                  "hdr"
                ][
                  "r"
                ]
                  <= 1)
              /\ retention_combined_monitor_small_retention_combined_small_vol[
                "refs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_3536_3
              ][
                "hdr"
              ][
                "v"
              ]
                \in { 1, 2, 3 }))
        /\ (retention_combined_monitor_small_retention_combined_small_vol[
            "intent"
          ][
            "i"
          ]
            < 0
          \/ (retention_combined_monitor_small_retention_combined_small_vol[
              "intent"
            ][
              "birth"
            ]
              > 0
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "intent"
            ][
              "birth"
            ]
              <= retention_combined_monitor_small_retention_combined_small_birth
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "bodies"
            ][
              retention_combined_monitor_small_retention_combined_small_vol[
                "intent"
              ][
                "i"
              ]
            ][
              "gen"
            ]
              = 0
            /\ retention_combined_monitor_small_retention_combined_small_vol[
              "intent"
            ][
              "hdr"
            ][
              "v"
            ]
              \in { 1, 2 }))
        /\ (\A retention_combined_monitor_small_retention_combined_small_o_3642_3 \in
        retention_combined_monitor_small_retention_combined_small_outputs:
          retention_combined_monitor_small_retention_combined_small_vol["h"]
              >= retention_combined_monitor_small_retention_combined_small_o_3642_3[
                "h"
              ]
            /\ (~(retention_combined_monitor_small_retention_combined_small_vol[
                "h"
              ]
                = retention_combined_monitor_small_retention_combined_small_o_3642_3[
                  "h"
                ])
              \/ ((~(retention_combined_monitor_small_retention_combined_small_o_3642_3[
                    "kind"
                  ]
                    = 1)
                  \/ retention_combined_monitor_small_retention_combined_small_vol[
                    "decided"
                  ]
                    = retention_combined_monitor_small_retention_combined_small_o_3642_3[
                      "v"
                    ])
                /\ (~(retention_combined_monitor_small_retention_combined_small_o_3642_3[
                    "kind"
                  ]
                    = 0)
                  \/ (retention_combined_monitor_small_retention_combined_small_vol[
                      "r"
                    ]
                      >= retention_combined_monitor_small_retention_combined_small_o_3642_3[
                        "r"
                      ]
                    /\ (~(retention_combined_monitor_small_retention_combined_small_vol[
                        "r"
                      ]
                        = retention_combined_monitor_small_retention_combined_small_o_3642_3[
                          "r"
                        ])
                      \/ retention_combined_monitor_small_retention_combined_small_vol[
                        "pc"
                      ]
                        = retention_combined_monitor_small_retention_combined_small_o_3642_3[
                          "v"
                        ])))))))
      /\ ((\A retention_combined_monitor_small_retention_combined_small_k_3536_4 \in
        { 0, 1, 2 }:
          retention_combined_monitor_small_retention_combined_small_dur["refs"][
              retention_combined_monitor_small_retention_combined_small_k_3536_4
            ][
              "i"
            ]
              < 0
            \/ ((0
                  <= retention_combined_monitor_small_retention_combined_small_dur[
                    "refs"
                  ][
                    retention_combined_monitor_small_retention_combined_small_k_3536_4
                  ][
                    "hdr"
                  ][
                    "r"
                  ]
                /\ retention_combined_monitor_small_retention_combined_small_dur[
                  "refs"
                ][
                  retention_combined_monitor_small_retention_combined_small_k_3536_4
                ][
                  "hdr"
                ][
                  "r"
                ]
                  <= 1)
              /\ retention_combined_monitor_small_retention_combined_small_dur[
                "refs"
              ][
                retention_combined_monitor_small_retention_combined_small_k_3536_4
              ][
                "hdr"
              ][
                "v"
              ]
                \in { 1, 2, 3 }))
        /\ (retention_combined_monitor_small_retention_combined_small_dur[
            "intent"
          ][
            "i"
          ]
            < 0
          \/ (retention_combined_monitor_small_retention_combined_small_dur[
              "intent"
            ][
              "birth"
            ]
              > 0
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "intent"
            ][
              "birth"
            ]
              <= retention_combined_monitor_small_retention_combined_small_birth
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "bodies"
            ][
              retention_combined_monitor_small_retention_combined_small_dur[
                "intent"
              ][
                "i"
              ]
            ][
              "gen"
            ]
              = 0
            /\ retention_combined_monitor_small_retention_combined_small_dur[
              "intent"
            ][
              "hdr"
            ][
              "v"
            ]
              \in { 1, 2 }))
        /\ (\A retention_combined_monitor_small_retention_combined_small_o_3642_4 \in
        retention_combined_monitor_small_retention_combined_small_outputs:
          retention_combined_monitor_small_retention_combined_small_dur["h"]
              >= retention_combined_monitor_small_retention_combined_small_o_3642_4[
                "h"
              ]
            /\ (~(retention_combined_monitor_small_retention_combined_small_dur[
                "h"
              ]
                = retention_combined_monitor_small_retention_combined_small_o_3642_4[
                  "h"
                ])
              \/ ((~(retention_combined_monitor_small_retention_combined_small_o_3642_4[
                    "kind"
                  ]
                    = 1)
                  \/ retention_combined_monitor_small_retention_combined_small_dur[
                    "decided"
                  ]
                    = retention_combined_monitor_small_retention_combined_small_o_3642_4[
                      "v"
                    ])
                /\ (~(retention_combined_monitor_small_retention_combined_small_o_3642_4[
                    "kind"
                  ]
                    = 0)
                  \/ (retention_combined_monitor_small_retention_combined_small_dur[
                      "r"
                    ]
                      >= retention_combined_monitor_small_retention_combined_small_o_3642_4[
                        "r"
                      ]
                    /\ (~(retention_combined_monitor_small_retention_combined_small_dur[
                        "r"
                      ]
                        = retention_combined_monitor_small_retention_combined_small_o_3642_4[
                          "r"
                        ])
                      \/ retention_combined_monitor_small_retention_combined_small_dur[
                        "pc"
                      ]
                        = retention_combined_monitor_small_retention_combined_small_o_3642_4[
                          "v"
                        ])))))))
      /\ retention_combined_monitor_small_retention_combined_small_vol["h"]
        >= retention_combined_monitor_small_retention_combined_small_dur["h"]
      /\ (~(retention_combined_monitor_small_retention_combined_small_vol["h"]
          = retention_combined_monitor_small_retention_combined_small_dur["h"])
        \/ retention_combined_monitor_small_retention_combined_small_vol["r"]
          >= retention_combined_monitor_small_retention_combined_small_dur["r"]))
      = TRUE)
    = TRUE)

================================================================================
(* Created by Apalache on Sun Nov 29 17:12:15 CET 2026 *)
(* https://github.com/apalache-mc/apalache *)
