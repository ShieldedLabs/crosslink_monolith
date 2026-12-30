------------------------------ MODULE Timing --------------------------------
EXTENDS Voting

\* # Tenderlink. Starting heights, entering rounds and advancing online time
\*
\* The four clocks are the propose timer, two separate prevote timers
\* (one per eligible step) and the precommit timer. A stopped clock differs
\* from an expired one. An old step's timer has no authority in a later step.
\* Stable means the engine returned from processing the current inputs.

\* ## Rule 0. The host may supply decisions this engine did not make.
\* Start the successor to a decided TFC using its ordered voting roster.
\* Clear all roles, including pending decisions and signing intents.
HeightStart(source, s) ==
    /\ s.height = source.height + 1
    /\ s.roster = source.roster /\ s.roster # <<>>
    /\ s.step = "PreRound" /\ s.round = 0
    /\ ~s.locked /\ ~s.valid /\ ~s.pending /\ ~s.proposal
    /\ ~s.entry /\ ~s.intent /\ s.votes = <<>> /\ s.own = <<>>
    /\ \A t \in 1..4 : ~s.clocks[t].active

Duration(params, timer, round) ==
    LET i == CASE timer = 1 -> 1 [] timer = 4 -> 3 [] OTHER -> 2
    IN params[i] + round * params[i + 3]

\* ## Rule 1. Enter round zero or a later round in the propose step.
\* Lock, valid certificate and pending decision survive. No counted votes
\* or proposal carry over from a round. Round zero keeps the inputs that arrived
\* while the height waited to start. Only a roster member signs the entry vote.
RoundStart(before, after, params) ==
    /\ after.step = "Propose"
    /\ IF before.step = "PreRound" THEN after.round = 0
       ELSE after.round > before.round
    /\ after.roles = before.roles
    /\ before.step = "PreRound" \/ (~after.proposal /\ after.votes = <<>>)
    /\ after.own = IF after.me = 0 THEN <<>>
                   ELSE <<[signer |-> after.me, round |-> after.round, phase |-> "E", value |-> 0]>>
    /\ params[4] > params[6] /\ params[6] > params[5] /\ params[5] > 0
    /\ after.clocks[1] = [active |-> TRUE, left |-> Duration(params, 1, after.round)]
    /\ \A i \in 2..4 : ~after.clocks[i].active

\* Decrease active timers by the online interval, stopping at zero. A tick
\* cannot create or rearm a timer. The waiting and decided steps do not run them.
Elapsed(step, delta, before, after) ==
    \A i \in 1..4 :
        LET t == before[i]
        IN after[i] =
            IF ~t.active \/ step \in {"PreRound", "Decided"} THEN t
            ELSE [active |-> TRUE, left |-> IF delta < t.left THEN t.left - delta ELSE 0]

AnyQuorum(s, phase) ==
    Quorum(s.weights, Signers({v \in Ballots(s.votes) : v.phase = phase /\ v.round = s.round}))

\* ## Rules 5 and 9. Count each seat once, including nil votes.
\* Check both directions. Only start a timer with the required quorum.
\* At a stable point with that quorum the timer must have started.
TimerRequired(s, i) ==
    CASE i = 2 -> s.step = "Propose" /\ AnyQuorum(s, "V")
      [] i = 3 -> s.step = "Prevote" /\ AnyQuorum(s, "V")
      [] i = 4 -> s.step \in {"Propose", "Prevote", "Precommit"} /\ AnyQuorum(s, "C")

TimerStart(s, i, before, params) ==
    /\ TimerRequired(s, i) /\ ~before[i].active
    /\ s.clocks = [before EXCEPT ![i] = [active |-> TRUE, left |-> Duration(params, i, s.round)]]

TimerPresent(s, i) == TimerRequired(s, i) => s.clocks[i].active

\* ## Rule 6. Either expiry while proposing requires a nil prevote.
\* The draft grants no extra time for a pending validation. Test it literally
\* at an actual prevote or at a stable point still waiting in the propose step.
Expired(t) == t.active /\ t.left = 0

ExpiryPrevote(step, clocks, cast, vote) ==
    (step = "Propose" /\ (Expired(clocks[1]) \/ Expired(clocks[2]))) =>
        (cast /\ vote = 0)

\* ## Rule 10. The timer alone is insufficient, including after restart.
\* Check the round-skip certificate against the precommits still counted at exit.
MayAdvance(s) == Expired(s.clocks[4]) /\ AnyQuorum(s, "C")

NextRound(s, target, proof) ==
    LET votes == Ballots(proof)
    IN /\ MayAdvance(s) /\ target = s.round + 1
       /\ votes \subseteq Ballots(s.votes)
       /\ Cardinality(Signers(votes)) = Len(proof)
       /\ \A v \in votes : v.phase = "C" /\ v.round = s.round
       /\ Quorum(s.weights, Signers(votes))

NoMissedAdvance(s) == ~MayAdvance(s)
=============================================================================
