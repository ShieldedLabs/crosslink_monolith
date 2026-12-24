------------------------------- MODULE Actions -------------------------------
EXTENDS Slashing
VARIABLES n, state, age, amount, current, fromTarget, bank, clear
vars == <<n, state, age, amount, current, fromTarget, bank, clear>>
Init == /\ n \in 9..12
        /\ state \in {"Missing", "Active", "Unbonding"}
        /\ age \in {0, 2, 3, 4} /\ amount \in {0, 1, 2, 3, 10}
        /\ current \in BOOLEAN /\ fromTarget \in BOOLEAN
        /\ bank \in {0, 2} /\ clear \in BOOLEAN
Next == UNCHANGED vars

\* Day 10..11. Test the opening, closing, activation, both sides of the
\* delay and the exact balance.
P == [period |-> 5, window |-> 2, delay |-> 3, staking |-> 10]
Bond == [state |-> state, target |-> "A", tx |-> "T", value |-> 2,
         created |-> n - age, unbonded |-> n - age]
Action(k) == [kind |-> k, amount |-> amount, powerOfTen |-> amount \in {1,10},
              source |-> IF fromTarget THEN "A" ELSE "B",
              spends |-> IF current THEN "T" ELSE "U",
              conversionNames |-> "T", conversionExpected |-> "T", conversionSigned |-> TRUE]
Kinds == {"Create", "ConvertFinalizerReward", "Redelegate", "Unbond", "Withdraw"}
Allowed == {k \in Kinds : ValidAction(P, n, Bond, bank, Action(k), clear)}

\* Compute the legal next actions by starting from the bond lifecycle.
Lifecycle ==
    LET day == n \in {10, 11}
    IN Allowed =
        IF n = 9 THEN {}
        ELSE CASE state = "Missing" ->
                    (IF day /\ amount \in {1,10} THEN {"Create"} ELSE {}) \cup
                    (IF amount \in {1,2} /\ bank = 2 THEN {"ConvertFinalizerReward"} ELSE {})
               [] ~current /\ state # "Missing" -> {}
               [] state = "Active" /\ current ->
                    (IF fromTarget THEN {"Redelegate"} ELSE {}) \cup
                    (IF day /\ age \in {3,4} THEN {"Unbond"} ELSE {})
               [] state = "Unbonding" /\ current ->
                    IF clear /\ day /\ age \in {3,4} /\ amount = 2 THEN {"Withdraw"} ELSE {}
               [] OTHER -> {}

\* The same authorized conversion with a fresh key is attempted before
\* and after the activation block pays two units of commission. Even a
\* previously empty balance can spend that credit. A later burn resets it.
ConversionAfterBurn ==
    LET fresh == [Bond EXCEPT !.state = "Missing"]
        spend(h, b) == ValidAction(P, h, fresh, b, Action("ConvertFinalizerReward"), clear)
    IN \A b \in 0..2 :
        /\ FinalizerRewardsBurn(TRUE, bank, b) = (b = 0)
        /\ FinalizerRewardsBurn(FALSE, bank, b) = (b = bank)
        /\ FinalizerRewardsBurn(TRUE, bank, b) =>
           /\ ~spend(10, b)
           /\ spend(11, b + 2) = (amount \in {1, 2})
           /\ spend(12, b + 2) = spend(11, b + 2)
ConversionAuthorization ==
    LET fresh == [Bond EXCEPT !.state = "Missing"]
        a == [Action("ConvertFinalizerReward") EXCEPT !.amount = 1]
    IN \A name \in {"T", "U"}, signed \in BOOLEAN :
        ValidAction(P, 10, fresh, 2,
            [a EXCEPT !.conversionNames = name, !.conversionSigned = signed], clear)
        = (name = "T" /\ signed)
==============================================================================
