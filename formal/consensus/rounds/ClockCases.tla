----------------------------- MODULE ClockCases -----------------------------
EXTENDS Timing
VARIABLE x
Next == UNCHANGED x

Off == [active |-> FALSE, left |-> 0]
On(n) == [active |-> TRUE, left |-> n]
Timers == {Off, On(0), On(1), On(3)}
Steps == {"Propose", "Prevote", "Precommit"}
Params == <<30, 5, 10, 3, 1, 2>>
Weights == {<<1,1,1,1>>, <<1,1,2,2>>}
Vote(i, r, phase, v) == [signer |-> i, round |-> r, phase |-> phase, value |-> v]
None == <<Off, Off, Off, Off>>

\* A gap in this engine's signing history can be filled by a decision learned
\* from the host. A stale certificate, vote, timer or role must not leak through.
Init0 == x \in [prior : 0..2, height : 1..4, roster : {<<>>, <<1,2>>, <<2,1>>},
                stale : 0..9]
TL0 ==
    LET a == [height |-> x.prior, roster |-> <<1,2>>]
        b == [height |-> x.height, roster |-> x.roster, step |-> "PreRound", round |-> 0,
              locked |-> x.stale = 1, valid |-> x.stale = 2, pending |-> x.stale = 3,
              proposal |-> x.stale = 4, entry |-> x.stale = 5, intent |-> x.stale = 6,
              votes |-> IF x.stale = 7 THEN <<1>> ELSE <<>>,
              own |-> IF x.stale = 8 THEN <<1>> ELSE <<>>,
              clocks |-> IF x.stale = 9 THEN [None EXCEPT ![1] = On(0)] ELSE None]
    IN HeightStart(a, b) = (x.height = x.prior + 1 /\ x.roster = a.roster /\ x.stale = 0)

\* Independent duration table, including the full first timer at round zero.
Init1 == x \in [start : BOOLEAN, round : 0..3, voter : BOOLEAN,
                keep : BOOLEAN, sign : BOOLEAN, early : BOOLEAN, held : BOOLEAN]
TL1 ==
    LET old == [step |-> IF x.start THEN "PreRound" ELSE "Prevote", round |-> 1, roles |-> 3]
        new == [step |-> "Propose", round |-> x.round, roles |-> IF x.keep THEN 3 ELSE 0,
                proposal |-> x.held, votes |-> <<>>, me |-> IF x.voter THEN 1 ELSE 0,
                own |-> IF x.sign THEN <<Vote(1,x.round,"E",0)>> ELSE <<>>,
                clocks |-> <<On(IF x.early THEN 29 ELSE <<30,33,36,39>>[x.round+1]), Off, Off, Off>>]
        allowed == IF x.start THEN x.round = 0 ELSE x.round > 1 /\ ~x.held
    IN /\ RoundStart(old, new, Params) = (allowed /\ x.keep /\ (x.sign = x.voter) /\ ~x.early)
       /\ \A delta \in 0..4, t \in Timers, u \in Timers :
              LET expected == CASE t = Off -> Off
                                [] t = On(0) -> On(0)
                                [] t = On(1) -> IF delta = 0 THEN On(1) ELSE On(0)
                                [] OTHER -> <<On(3),On(2),On(1),On(0),On(0)>>[delta+1]
              IN Elapsed("Propose", delta, <<t,t,t,t>>, <<u,u,u,u>>) = (u = expected)

\* At three signers the first roster has a quorum. The second has exactly
\* two thirds. Include nil and different values in one row of votes.
Votes(phase) == [i \in 1..x.n |-> Vote(i, 2, phase, i % 3)]
Enough == x.n = 4 \/ (x.n = 3 /\ x.weights[3] = 1)
State(votes, clocks) ==
    [weights |-> x.weights, step |-> x.step, round |-> 2, votes |-> votes, clocks |-> clocks]
Arming(indices) ==
    x \in [step : Steps, n : 0..4, weights : Weights, timer : indices,
           already : BOOLEAN, delay : {0,7,14}, phase : {"V","C"}]
Init5 == Arming(2..3)
Init9 == Arming({4})
Previous == IF x.already THEN [None EXCEPT ![x.timer] = On(0)] ELSE None
Armed == State(Votes(x.phase), [None EXCEPT ![x.timer] = On(x.delay)])
Stayed == State(Votes(x.phase), Previous)
TL5 ==
    LET active == IF x.timer = 2 THEN x.step = "Propose" ELSE x.step = "Prevote"
        due == active /\ x.phase = "V" /\ Enough
    IN /\ TimerStart(Armed, x.timer, Previous, Params) = (due /\ ~x.already /\ x.delay = 7)
       /\ TimerPresent(Stayed, x.timer) = (~due \/ x.already)
TL9 ==
    LET due == x.phase = "C" /\ Enough
    IN /\ TimerStart(Armed, 4, Previous, Params) = (due /\ ~x.already /\ x.delay = 14)
       /\ TimerPresent(Stayed, 4) = (~due \/ x.already)

Init6 == x \in [step : Steps, proposal : Timers, prevote : Timers, cast : BOOLEAN, vote : 0..1]
TL6 ==
    LET due == x.step = "Propose" /\ On(0) \in {x.proposal, x.prevote}
    IN ExpiryPrevote(x.step, <<x.proposal, x.prevote, Off, Off>>, x.cast, x.vote) =
       (~due \/ (x.cast /\ x.vote = 0))

Init10 == x \in [step : Steps, n : 0..4, weights : Weights, timer : Timers,
                 phase : {"V","C"}, target : 2..4, complete : BOOLEAN]
TL10 ==
    LET votes == Votes(x.phase)
        s == State(votes, <<Off, Off, Off, x.timer>>)
        due == x.timer = On(0) /\ x.phase = "C" /\ Enough
        proof == IF x.complete THEN votes ELSE <<>>
    IN /\ NextRound(s, x.target, proof) = (due /\ x.target = 3 /\ x.complete)
       /\ NoMissedAdvance(s) = ~due
=============================================================================
