------------------------------- MODULE Actions -------------------------------
EXTENDS Slashing
VARIABLES n, state, age, amount, current, fromTarget, bank, clear
vars == <<n, state, age, amount, current, fromTarget, bank, clear>>
Init == /\ n \in 9..12
        /\ state \in {"Missing", "Active", "Unbonding", "Withdrawn", "Burned"}
        /\ age \in {0, 2, 3, 4} /\ amount \in {0, 1, 2, 3, 10}
        /\ current \in BOOLEAN /\ fromTarget \in BOOLEAN
        /\ bank \in {0, 2} /\ clear \in BOOLEAN
Next == UNCHANGED vars

\* Day 10..11. Test the opening, closing, activation, both sides of the
\* delay and the exact balance. Calendar, spend and finality rules are on.
P == [period |-> 5, window |-> 2, delay |-> 3, staking |-> 10,
      split |-> 10, txids |-> 10, finality |-> 10]
Bond == [state |-> state, target |-> "A", tx |-> "T", value |-> 2,
         created |-> n - age, unbonded |-> n - age]
Action(k) == [kind |-> k, amount |-> amount, powerOfTen |-> amount \in {1,10},
              source |-> IF fromTarget THEN "A" ELSE "B",
              spends |-> IF current THEN "T" ELSE "U"]
Kinds == {"Create", "Convert", "Retarget", "Unbond", "Withdraw"}
Allowed == {k \in Kinds : ValidAction(P, n, Bond, bank, Action(k), clear)}

\* Compute the legal next actions by starting from the bond lifecycle.
Lifecycle ==
    LET day == n \in {10, 11}
    IN Allowed =
        IF n = 9 THEN {}
        ELSE CASE state = "Missing" ->
                    (IF day /\ amount \in {1,10} THEN {"Create"} ELSE {}) \cup
                    (IF amount \in {1,2} /\ bank = 2 THEN {"Convert"} ELSE {})
               [] ~current /\ state # "Missing" -> {}
               [] state = "Active" /\ current ->
                    (IF fromTarget THEN {"Retarget"} ELSE {}) \cup
                    (IF day /\ age \in {3,4} THEN {"Unbond"} ELSE {})
               [] state = "Unbonding" /\ current ->
                    IF clear /\ day /\ age \in {3,4} /\ amount = 2 THEN {"Withdraw"} ELSE {}
               [] OTHER -> {}

\* The same authorized conversion with a fresh key is attempted before
\* and after the activation block pays two units of commission. Even a
\* previously empty lockbox can spend that credit. A later burn resets it.
ConversionAfterBurn ==
    LET fresh == [Bond EXCEPT !.state = "Missing"]
        spend(h, b) == ValidAction(P, h, fresh, b, Action("Convert"), clear)
    IN \A b \in 0..2 :
        /\ LockboxBurn(TRUE, bank, b) = (b = 0)
        /\ LockboxBurn(FALSE, bank, b) = (b = bank)
        /\ LockboxBurn(TRUE, bank, b) =>
           /\ ~spend(10, b)
           /\ spend(11, b + 2) = (amount \in {1, 2})
           /\ spend(12, b + 2) = spend(11, b + 2)
==============================================================================
