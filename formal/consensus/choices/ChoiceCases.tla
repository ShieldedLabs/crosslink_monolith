----------------------------- MODULE ChoiceCases ---------------------------
EXTENDS Choices
VARIABLE x
Next == UNCHANGED x

\* Four seats. Seat numbers start at 1 in Voting. For height 6 the draft's
\* example gives proposer positions 2,3,0,1 (zero-based) in the first four rounds.
Role(v, r) == [value |-> v, round |-> r]
Intent(present, v) == [present |-> present, value |-> v]
Init2 == x \in [round : 0..3, me : 1..4, remembered : BOOLEAN, yes : BOOLEAN]
TL2 ==
    LET r == x.round
        carry == x.remembered /\ r > 0
        last == Role(IF carry THEN 1 ELSE 0, 0)
        leader == <<3,4,1,2>>[r+1]
    IN \A v \in 0..2, fresh \in BOOLEAN, prior \in 0..1 :
          LET p == [round |-> r, signer |-> x.me, value |-> v, fresh |-> fresh, prior |-> prior]
          IN ProposalChoice(6, r, 4, x.me, last, x.yes, p) =
             (x.me = leader /\ IF carry /\ x.yes THEN ~fresh /\ prior = 0 /\ v = 1 ELSE fresh /\ v > 0)

\* Compare all possible votes with the set of responses permitted now.
\* An empty set means wait. The current proposal is value 1 in round 3.
Init3 == x \in [lock : 0..2, valid : BOOLEAN, checking : BOOLEAN,
                yes : BOOLEAN, expired : BOOLEAN]
Init4 == x \in [lock : 0..2, age : 0..2, prior : 0..2, justified : BOOLEAN,
                valid : BOOLEAN, checking : BOOLEAN, yes : BOOLEAN, expired : BOOLEAN]
Allowed(authorized, refused) ==
    IF x.expired THEN {0}
    ELSE IF x.checking THEN {}
    ELSE IF refused THEN {0}
    ELSE IF authorized /\ x.yes THEN {1}
    ELSE {}
TL3 ==
    LET p == [fresh |-> TRUE, value |-> 1, valid |-> x.valid, checking |-> x.checking]
        denied == x.lock = 2 \/ ~x.valid
    IN {v \in 0..2 : FreshPrevote(p, Role(x.lock, 0), x.yes, x.expired, v)}
       = Allowed(TRUE, denied)
TL4 ==
    LET p == [fresh |-> FALSE, value |-> 1, valid |-> x.valid, checking |-> x.checking,
              round |-> 3, prior |-> x.prior, justified |-> x.justified]
        denied == ~x.valid \/ (x.justified /\ x.lock = 2 /\ x.prior < x.age)
        votes == [i \in 1..3 |-> [value |-> 1, signer |-> i, phase |-> "V", round |-> x.prior]]
        proof == [value |-> 1, round |-> x.prior, phase |-> "V",
                  votes |-> IF x.justified THEN votes ELSE <<>>]
    IN {v \in 0..2 : ReproposalPrevote(<<1,1,1,1>>, p, proof, Role(x.lock, x.age),
                                     x.yes, x.expired, v)}
       = Allowed(x.justified, denied)

\* Weights 1,1,2,2 total six. The first three seats are exactly two thirds.
\* For equal weights the first three form a quorum. A late quorum for value
\* 1 in round 2 may replace the valid value but the lock must stay on 2.
Weights == {<<1,1,1,1>>, <<1,1,2,2>>}
Enough == x.count = 4 \/ (x.weights[3] = 1 /\ x.count = 3)
Votes(phase, v) ==
    [i \in 1..x.count |-> [value |-> v, signer |-> i, phase |-> phase, round |-> 2]]
Cert(phase) ==
    [value |-> 1, round |-> 2, phase |-> phase, votes |-> Votes(phase, 1)]
Former(pc) == [lock |-> Role(2, 0), valid |-> Role(2, 0), pc |-> pc]
Init7 ==
    x \in [weights : Weights, count : 0..4, member : BOOLEAN, yes : BOOLEAN,
           valid : BOOLEAN, step : {"Propose", "Prevote", "Precommit"}]
TL7 ==
    LET p == [value |-> 1, body |-> 1, round |-> 2, valid |-> x.valid]
        early == x.step = "Prevote"
        old == Former(Intent(~early /\ x.member, 0))
        allowed == Enough /\ x.valid /\ (x.yes \/ ~x.member) /\ x.step # "Propose"
    IN \A relock \in BOOLEAN, sign \in BOOLEAN :
          LET after == [valid |-> Role(1,2),
                        lock |-> IF relock THEN Role(1,2) ELSE old.lock,
                        pc |-> IF sign THEN Intent(TRUE,1) ELSE old.pc]
          IN AdoptValue(x.weights, x.step, p, x.member, x.yes, Votes("V",1),
                        Cert("V"), old, after) =
             (allowed /\ (relock = early) /\ (sign = (early /\ x.member)))

Init8 ==
    x \in [weights : Weights, count : 0..4, expired : BOOLEAN, value : 0..1,
           step : {"Propose", "Prevote", "Precommit"}]
TL8 ==
    LET old == Former(Intent(FALSE, 0))
        next == Former(Intent(TRUE, 0))
    IN NilPrecommit(x.weights, x.step, 2, Votes("V", x.value), x.expired, old, next) =
       (x.step = "Prevote" /\ (x.expired \/ (Enough /\ x.value = 0)))

Init12 ==
    x \in [weights : Weights, count : 0..4, valid : BOOLEAN, signer : 1..4,
           value : 0..2, body : 1..2, phase : {"C","V"}, fresh : BOOLEAN, prior : 0..2]
TL12 ==
    LET p == [value |-> x.value, body |-> x.body, round |-> 2, valid |-> x.valid,
              signer |-> x.signer, prior |-> x.prior, fresh |-> x.fresh]
    IN Decision(6, x.weights, p, Cert(x.phase)) =
       (Enough /\ x.valid /\ x.value = 1 /\ x.body = 1 /\ x.signer = 1
        /\ x.phase = "C" /\ (x.fresh \/ x.prior < 2))
=============================================================================
