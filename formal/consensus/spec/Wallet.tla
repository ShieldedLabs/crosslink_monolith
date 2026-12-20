----------------------------- MODULE Wallet -----------------------------
EXTENDS Finality

\* # Wallet views in the Trailing Finality draft
\*
\* A view contains best (the path from genesis to the selected tip) and
\* fin (the exact marker, or "-" before activation). Assume F1. These
\* definitions concern a successful read. WL4 gates disclosure separately.

\* ## WL1. What the node reports
\*
\* A path position is one more than a block height. Zero denotes absence.
Position(path, block) ==
    IF Contains(path, block)
    THEN CHOOSE i \in 1..Len(path) : path[i] = block
    ELSE 0

\* Depth counts the block itself. The tip has one confirmation.
Confirmations(best, block) ==
    IF Contains(best, block) THEN Len(best) - Position(best, block) + 1 ELSE 0

\* A transaction can occur on several branches. Only its occurrence
\* on the selected chain counts. An unmined transaction has no status.
ContainingBlock(best, occurrences) ==
    LET matches == {b \in {best[i] : i \in 1..Len(best)} : Contains(occurrences, b)}
    IN IF matches = {} THEN "-" ELSE CHOOSE b \in matches : TRUE

BlockStatus(view, block) ==
    IF ~Contains(view.best, block) THEN "OffBest"
    ELSE IF Position(view.best, block) <= Position(view.best, view.fin)
         THEN "Final"
         ELSE "Confirmed"

TxStatus(view, occurrences) ==
    LET block == ContainingBlock(view.best, occurrences)
    IN IF block = "-" THEN "NoBlock" ELSE BlockStatus(view, block)

\* The best-tip and final-tip queries are separate calls. An absent
\* marker has no height. L2 applies to notifications of a new marker.
WalletTip(view, final, hash) ==
    hash = (IF final THEN view.fin ELSE view.best[Len(view.best)])

\* ## WL2. Use one moment for both inputs
\*
\* during lists the possible views between invocation and completion.
\* Compare the two identities together. An absent transaction needs
\* only the selected chain. No finality decision is made in that case.
Sampled(view, tip, marker) ==
    /\ tip = view.best[Len(view.best)]
    /\ marker = view.fin

OneMoment(during, tip, marker) ==
    \E i \in 1..Len(during) : Sampled(during[i], tip, marker)

\* ## WL3. Confirmations alone do not imply finality
\*
\* The node's MUST follows from S1. The wallet SHOULD also require a
\* final answer from its node and show confirmation depth separately.
MayCallFinal(view, block, saysFinal) ==
    saysFinal => Contains(SubSeq(view.best, 1, Position(view.best, view.fin)), block)

WalletDisplay(nodeStatus, saysFinal, shownDepth, depth) ==
    /\ saysFinal => nodeStatus = "Final"
    /\ shownDepth = depth

\* ## WL4. Disclosure gate (SHOULD)
\*
\* The release supplies a checkpoint hash. 'stamp' is the timestamp of
\* fin itself. Interpret "within" inclusively in either direction. The
\* draft has not assigned a value to recency.
ReadyToReport(view, checkpoint, stamp, now, recency) ==
    /\ Contains(view.best, checkpoint)
    /\ Position(view.best, view.fin) >= Position(view.best, checkpoint)
    /\ stamp <= now + recency
    /\ now <= stamp + recency

Disclosure(view, checkpoint, stamp, now, recency, reportsFinality) ==
    reportsFinality => ReadyToReport(view, checkpoint, stamp, now, recency)
===========================================================================
