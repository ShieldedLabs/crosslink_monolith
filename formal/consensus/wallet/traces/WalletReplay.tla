-------------------------- MODULE WalletReplay --------------------------
EXTENDS Wallet
CONSTANT Rows
VARIABLE row

Init == row = 1
Next == IF row = Len(Rows) THEN UNCHANGED row ELSE row' = row + 1

StatusRead(r) == r.kind \in {"Block", "Tx"}
BlockOf(r, v) ==
    IF r.kind = "Block" THEN r.query ELSE ContainingBlock(v.best, r.blocks)

\* In a negative lookup only the chain was read. An absent transaction
\* never goes through the marker-dependent classification.
Matches(r, v) ==
    IF r.marker = "unread"
    THEN r.kind = "Tx" /\ r.tip = v.best[Len(v.best)] /\ r.answer = "NoBlock"
    ELSE Sampled(v, r.tip, r.marker)

ObservedWL2 ==
    LET r == Rows[row]
    IN IF ~StatusRead(r) THEN TRUE
       ELSE IF r.marker = "unread" THEN \E i \in 1..Len(r.during) : Matches(r, r.during[i])
       ELSE OneMoment(r.during, r.tip, r.marker)

ObservedWL3 ==
    LET r == Rows[row]
    IN IF ~StatusRead(r) THEN TRUE
       ELSE \E i \in 1..Len(r.during) :
           LET v == r.during[i]
           IN MayCallFinal(v, BlockOf(r, v), r.reply = "Final" \/ r.answer = "Final")

\* Compare the lookup, the state service's classification and the
\* returned JSON. All of them must agree with the same possible view.
StatusOK(r, v) ==
    LET b == BlockOf(r, v)
    IN /\ Matches(r, v)
       /\ r.position = Position(v.best, b)
       /\ r.answer = r.reply
       /\ IF r.kind = "Tx"
          THEN /\ r.reply = TxStatus(v, r.blocks)
               /\ r.depth = Confirmations(v.best, b)
          ELSE r.reply = BlockStatus(v, b)

\* Header and tip calls in the fixture are quiescent. The status enum
\* omits depth. A separate successful header read tests that view only.
ObservedWL1 ==
    LET r == Rows[row]
        v == r.during[1]
    IN CASE StatusRead(r) -> \E i \in 1..Len(r.during) : StatusOK(r, r.during[i])
         [] r.kind = "VerboseTx" ->
            \E i \in 1..Len(r.during) :
                LET best == r.during[i].best
                    b == ContainingBlock(best, r.blocks)
                IN /\ b # "-"
                   /\ r.txid = r.query
                   /\ r.active
                   /\ r.hash = b
                   /\ r.position = Position(best, b)
                   /\ r.depth = Confirmations(best, b)
         [] r.kind = "Header" ->
            /\ r.query = r.hash
            /\ r.position = Position(v.best, r.hash)
            /\ r.depth = Confirmations(v.best, r.hash)
         [] OTHER ->
            /\ WalletTip(v, r.kind = "FinalTip", r.hash)
            /\ r.withHeight => r.position = Position(v.best, r.hash)
===========================================================================
